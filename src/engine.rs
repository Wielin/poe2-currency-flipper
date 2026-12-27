use std::cmp::Ordering;

use crate::config::Fees;
use crate::rate::Fraction;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Currency {
    Exalted,
    Chaos,
    Divine,
    Item,
}

/// Ceny w kierunku, w którym faktycznie handlujesz.
#[derive(Debug, Clone, Copy, Default)]
pub struct Prices {
    /// Ile Ex płacisz za 1 X.
    pub item_cost_ex: Option<Fraction>,
    /// Ile dostajesz za 1 X.
    pub item_sells_ex: Option<Fraction>,
    pub item_sells_divine: Option<Fraction>,
    pub item_sells_chaos: Option<Fraction>,
    /// Ile Ex dostajesz za 1 Divine / 1 Chaos.
    pub divine_sells_ex: Option<Fraction>,
    pub chaos_sells_ex: Option<Fraction>,
}

#[derive(Debug, Clone, Copy)]
pub struct Budget {
    pub exalted: u64,
    /// `None` oznacza brak limitu.
    pub gold: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub pay_currency: Currency,
    pub pay: i128,
    pub receive_currency: Currency,
    pub receive: i128,
    pub gold: i128,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteResult {
    pub steps: Vec<Step>,
    /// `false`: zostajesz w Divine/Chaos, a zysk jest tylko wyceną.
    pub realized: bool,
    pub spent_ex: i128,
    pub unspent_ex: i128,
    pub final_value_ex: Fraction,
    pub gold: i128,
}

impl RouteResult {
    pub fn is_empty(&self) -> bool {
        self.spent_ex == 0
    }

    pub fn profit_ex(&self) -> Fraction {
        self.final_value_ex - self.spent_ex
    }

    pub fn profit_percent(&self) -> Option<Fraction> {
        (self.spent_ex > 0).then(|| self.profit_ex() * 100 / self.spent_ex)
    }

    pub fn profit_per_100k_gold(&self) -> Option<Fraction> {
        (self.gold > 0).then(|| self.profit_ex() * 100_000 / self.gold)
    }

    pub fn is_loss(&self) -> bool {
        self.profit_ex() < Fraction::from_integer(0)
    }

    pub fn path(&self) -> Vec<Currency> {
        self.steps
            .first()
            .map(|s| s.pay_currency)
            .into_iter()
            .chain(self.steps.iter().map(|s| s.receive_currency))
            .collect()
    }
}

/// `rate`: ile sztuk `to` dostajesz za jedną sztukę `from`.
#[derive(Debug, Clone, Copy)]
struct Leg {
    from: Currency,
    to: Currency,
    rate: Fraction,
    fee: i128,
}

/// Liczy wszystkie trasy, dla których podano kursy. Najlepsze na 100 tys. golda są pierwsze.
pub fn evaluate(prices: &Prices, item_fee: u64, fees: &Fees, budget: Budget) -> Vec<RouteResult> {
    let Some(cost) = prices.item_cost_ex else {
        return Vec::new();
    };
    let leg = |from, to, rate, fee: u64| Leg {
        from,
        to,
        rate,
        fee: fee.into(),
    };
    let buy = leg(Currency::Exalted, Currency::Item, cost.recip(), item_fee);
    let mut results = Vec::new();

    for (currency, sells, back, fee) in [
        (
            Currency::Divine,
            prices.item_sells_divine,
            prices.divine_sells_ex,
            fees.divine,
        ),
        (
            Currency::Chaos,
            prices.item_sells_chaos,
            prices.chaos_sells_ex,
            fees.chaos,
        ),
    ] {
        let (Some(sells), Some(back)) = (sells, back) else {
            continue;
        };
        let sell = leg(Currency::Item, currency, sells, fee);
        let close = leg(currency, Currency::Exalted, back, fees.exalted);
        results.push(solve(&[buy, sell, close], None, budget));
        results.push(solve(&[buy, sell], Some(back), budget));
    }
    if let Some(sells) = prices.item_sells_ex {
        let sell = leg(Currency::Item, Currency::Exalted, sells, fees.exalted);
        results.push(solve(&[buy, sell], None, budget));
    }

    results.sort_by(compare);
    results
}

fn compare(a: &RouteResult, b: &RouteResult) -> Ordering {
    a.is_empty()
        .cmp(&b.is_empty())
        .then_with(|| b.profit_per_100k_gold().cmp(&a.profit_per_100k_gold()))
        .then_with(|| b.profit_ex().cmp(&a.profit_ex()))
}

/// Gold nie maleje wraz z kwotą w Ex, więc największą kwotę znajduje wyszukiwanie binarne.
fn solve(legs: &[Leg], valuation: Option<Fraction>, budget: Budget) -> RouteResult {
    let limit = i128::from(budget.exalted);
    let fits = |steps: &[Step]| {
        budget
            .gold
            .is_none_or(|gold| total_gold(steps) <= i128::from(gold))
    };

    let mut best = plan(legs, limit);
    if !fits(&best) {
        let (mut ok, mut too_much) = (0, limit);
        while too_much - ok > 1 {
            let middle = ok + (too_much - ok) / 2;
            if fits(&plan(legs, middle)) {
                ok = middle;
            } else {
                too_much = middle;
            }
        }
        best = plan(legs, ok);
    }

    let spent = best.first().map_or(0, |s| s.pay);
    let received = best.last().map_or(0, |s| s.receive);
    RouteResult {
        realized: valuation.is_none(),
        spent_ex: spent,
        unspent_ex: limit - spent,
        final_value_ex: valuation.unwrap_or(Fraction::from_integer(1)) * received,
        gold: total_gold(&best),
        steps: best,
    }
}

fn total_gold(steps: &[Step]) -> i128 {
    steps.iter().map(|s| s.gold).sum()
}

/// W przód: ile najwyżej da się uzyskać. Wstecz: ile minimalnie trzeba na to wydać,
/// żeby nie kupować (i nie opłacać goldem) sztuk, które zostałyby jako reszta.
fn plan(legs: &[Leg], start: i128) -> Vec<Step> {
    let mut wanted = legs.iter().fold(start, |amount, leg| {
        (leg.rate * amount).floor().to_integer()
    });

    let mut steps: Vec<Step> = legs
        .iter()
        .rev()
        .map(|leg| {
            let receive = wanted;
            wanted = (Fraction::from_integer(receive) / leg.rate)
                .ceil()
                .to_integer();
            Step {
                pay_currency: leg.from,
                pay: wanted,
                receive_currency: leg.to,
                receive,
                gold: receive * leg.fee,
            }
        })
        .collect();
    steps.reverse();
    steps
}
