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
    /// Ile Divine / Chaos płacisz za 1 X.
    pub item_cost_divine: Option<Fraction>,
    pub item_cost_chaos: Option<Fraction>,
    /// Ile dostajesz za 1 X.
    pub item_sells_ex: Option<Fraction>,
    pub item_sells_divine: Option<Fraction>,
    pub item_sells_chaos: Option<Fraction>,
    /// Ile Ex dostajesz za 1 Divine / 1 Chaos.
    pub divine_sells_ex: Option<Fraction>,
    pub chaos_sells_ex: Option<Fraction>,
}

/// Budżety walut są niezależne: każda trasa korzysta tylko z budżetu swojej waluty startowej.
#[derive(Debug, Clone, Copy, Default)]
pub struct Budget {
    /// `None` oznacza, że od tej waluty nie zaczynasz.
    pub exalted: Option<u64>,
    pub divine: Option<u64>,
    pub chaos: Option<u64>,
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
    /// `false`: nie wracasz ani na Ex, ani na walutę startową, a zysk jest tylko wyceną.
    pub realized: bool,
    pub start: Currency,
    /// Ilości w walucie startowej.
    pub spent: i128,
    pub unspent: i128,
    pub spent_value_ex: Fraction,
    pub final_value_ex: Fraction,
    pub gold: i128,
}

impl RouteResult {
    pub fn is_empty(&self) -> bool {
        self.spent == 0
    }

    pub fn profit_ex(&self) -> Fraction {
        self.final_value_ex - self.spent_value_ex
    }

    pub fn profit_percent(&self) -> Option<Fraction> {
        (!self.is_empty()).then(|| self.profit_ex() * 100 / self.spent_value_ex)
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

/// Liczy wszystkie trasy, dla których podano kursy i budżet waluty startowej.
/// Najlepsze na 100 tys. golda są pierwsze.
pub fn evaluate(prices: &Prices, item_fee: u64, fees: &Fees, budget: Budget) -> Vec<RouteResult> {
    use Currency::*;
    let one = Some(Fraction::from_integer(1));
    let leg = |from, to, rate, fee: u64| Leg {
        from,
        to,
        rate,
        fee: fee.into(),
    };
    let starts = [
        (Exalted, prices.item_cost_ex, one, budget.exalted),
        (
            Divine,
            prices.item_cost_divine,
            prices.divine_sells_ex,
            budget.divine,
        ),
        (
            Chaos,
            prices.item_cost_chaos,
            prices.chaos_sells_ex,
            budget.chaos,
        ),
    ];
    let sales = [
        (
            Divine,
            prices.item_sells_divine,
            prices.divine_sells_ex,
            fees.divine,
        ),
        (
            Chaos,
            prices.item_sells_chaos,
            prices.chaos_sells_ex,
            fees.chaos,
        ),
        (Exalted, prices.item_sells_ex, one, fees.exalted),
    ];

    let mut results = Vec::new();
    for (start, cost, start_value, limit) in starts {
        let (Some(cost), Some(start_value), Some(limit)) = (cost, start_value, limit) else {
            continue;
        };
        let funds = Funds {
            limit: limit.into(),
            value_ex: start_value,
            gold: budget.gold.map(i128::from),
        };
        let buy = leg(start, Item, cost.recip(), item_fee);
        for (target, sells, value, fee) in sales {
            let (Some(sells), Some(value)) = (sells, value) else {
                continue;
            };
            let sell = leg(Item, target, sells, fee);
            let returned = target == Exalted || target == start;
            results.push(solve(&[buy, sell], value, returned, funds));
            if !returned {
                let close = leg(target, Exalted, value, fees.exalted);
                let one = Fraction::from_integer(1);
                results.push(solve(&[buy, sell, close], one, true, funds));
            }
        }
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

/// Czym dysponuje trasa: waluta startowa, jej wartość w Ex za sztukę i gold.
#[derive(Debug, Clone, Copy)]
struct Funds {
    limit: i128,
    value_ex: Fraction,
    gold: Option<i128>,
}

/// Gold nie maleje wraz z wydaną kwotą, więc największą kwotę znajduje wyszukiwanie binarne.
/// `valuation` to wartość w Ex jednej sztuki waluty końcowej.
fn solve(legs: &[Leg], valuation: Fraction, realized: bool, funds: Funds) -> RouteResult {
    let limit = funds.limit;
    let fits = |steps: &[Step]| funds.gold.is_none_or(|gold| total_gold(steps) <= gold);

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
        realized,
        start: legs[0].from,
        spent,
        unspent: limit - spent,
        spent_value_ex: funds.value_ex * spent,
        final_value_ex: valuation * received,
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
