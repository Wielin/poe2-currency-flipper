use std::cmp::Ordering;

use crate::book::{Book, Fill};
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
#[derive(Debug, Clone, Default)]
pub struct Prices {
    /// Ile Ex płacisz za 1 X.
    pub item_cost_ex: Option<Book>,
    /// Ile Divine / Chaos płacisz za 1 X.
    pub item_cost_divine: Option<Book>,
    pub item_cost_chaos: Option<Book>,
    /// Ile dostajesz za 1 X.
    pub item_sells_ex: Option<Book>,
    pub item_sells_divine: Option<Book>,
    pub item_sells_chaos: Option<Book>,
    /// Ile Ex dostajesz za 1 Divine / 1 Chaos.
    pub divine_sells_ex: Option<Book>,
    pub chaos_sells_ex: Option<Book>,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub pay_currency: Currency,
    pub pay: i128,
    pub receive_currency: Currency,
    pub receive: i128,
    pub gold: i128,
    /// Kolejne oferty, z których składa się krok.
    pub fills: Vec<Fill>,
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
    /// Kwotę ogranicza zapas ofert albo to, że dalsze oferty psują wynik.
    pub limited_by_offers: bool,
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

/// `offers`: ile sztuk `to` dostajesz za jedną sztukę `from`.
#[derive(Debug, Clone)]
struct Leg {
    from: Currency,
    to: Currency,
    offers: Book,
    fee: i128,
}

/// Liczy wszystkie trasy, dla których podano kursy i budżet waluty startowej.
/// Najlepsze na 100 tys. golda są pierwsze.
pub fn evaluate(prices: &Prices, item_fee: u64, fees: &Fees, budget: Budget) -> Vec<RouteResult> {
    use Currency::*;
    let one = Some(Book::from(Fraction::from_integer(1)));
    let leg = |from, to, offers, fee: u64| Leg {
        from,
        to,
        offers,
        fee: fee.into(),
    };
    let starts = [
        (Exalted, &prices.item_cost_ex, &one, budget.exalted),
        (
            Divine,
            &prices.item_cost_divine,
            &prices.divine_sells_ex,
            budget.divine,
        ),
        (
            Chaos,
            &prices.item_cost_chaos,
            &prices.chaos_sells_ex,
            budget.chaos,
        ),
    ];
    let sales = [
        (
            Divine,
            &prices.item_sells_divine,
            &prices.divine_sells_ex,
            fees.divine,
        ),
        (
            Chaos,
            &prices.item_sells_chaos,
            &prices.chaos_sells_ex,
            fees.chaos,
        ),
        (Exalted, &prices.item_sells_ex, &one, fees.exalted),
    ];

    let mut results = Vec::new();
    for (start, cost, start_value, limit) in starts {
        let (Some(cost), Some(start_value), Some(limit)) = (cost, start_value, limit) else {
            continue;
        };
        let funds = Funds {
            limit: limit.into(),
            value_ex: start_value.best(),
            gold: budget.gold.map(i128::from),
        };
        let buy = leg(start, Item, cost.recip(), item_fee);
        for (target, sells, value, fee) in &sales {
            let (Some(sells), Some(value)) = (sells, value) else {
                continue;
            };
            let target = *target;
            let sell = leg(Item, target, sells.clone(), *fee);
            let returned = target == Exalted || target == start;
            let mut legs = vec![buy.clone(), sell];
            results.push(solve(&legs, value.best(), returned, funds));
            if !returned {
                legs.push(leg(target, Exalted, value.clone(), fees.exalted));
                results.push(solve(&legs, Fraction::from_integer(1), true, funds));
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
/// Przy ofertach z limitem zapasu wybiera kwotę o największym zysku: każda kolejna oferta jest
/// gorsza, więc od pewnego miejsca kupowanie głębiej traci.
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

    let profit = |steps: &[Step]| {
        let received = steps.last().map_or(0, |s| s.receive);
        valuation * received - funds.value_ex * steps.first().map_or(0, |s| s.pay)
    };
    let affordable = best.first().map_or(0, |s| s.pay);
    let mut limited_by_offers = legs
        .iter()
        .zip(&best)
        .any(|(leg, step)| leg.offers.total() == Some(step.receive));
    for amount in level_ends(legs).into_iter().filter(|a| *a < affordable) {
        let steps = plan(legs, amount);
        if steps[0].pay > 0 && profit(&steps) > profit(&best) {
            best = steps;
            limited_by_offers = true;
        }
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
        limited_by_offers,
    }
}

/// Kwoty startowe, przy których w którymś kroku kończy się kolejna oferta.
fn level_ends(legs: &[Leg]) -> Vec<i128> {
    let mut amounts = Vec::new();
    for (index, leg) in legs.iter().enumerate() {
        let mut received = 0;
        for stock in leg.offers.levels().iter().map_while(|l| l.stock) {
            received += stock;
            let start = legs[..=index]
                .iter()
                .rev()
                .try_fold(received, |wanted, leg| {
                    let available = leg.offers.total().is_none_or(|total| wanted <= total);
                    available.then(|| cost(&leg.offers.fills(wanted)))
                });
            amounts.extend(start);
        }
    }
    amounts
}

fn cost(fills: &[Fill]) -> i128 {
    fills.iter().map(|f| f.pay).sum()
}

fn total_gold(steps: &[Step]) -> i128 {
    steps.iter().map(|s| s.gold).sum()
}

/// W przód: ile najwyżej da się uzyskać. Wstecz: ile minimalnie trzeba na to wydać,
/// żeby nie kupować (i nie opłacać goldem) sztuk, które zostałyby jako reszta.
fn plan(legs: &[Leg], start: i128) -> Vec<Step> {
    let mut wanted = legs
        .iter()
        .fold(start, |amount, leg| leg.offers.receive(amount));

    let mut steps: Vec<Step> = legs
        .iter()
        .rev()
        .map(|leg| {
            let receive = wanted;
            let fills = leg.offers.fills(receive);
            wanted = cost(&fills);
            Step {
                pay_currency: leg.from,
                pay: wanted,
                receive_currency: leg.to,
                receive,
                gold: receive * leg.fee,
                fills,
            }
        })
        .collect();
    steps.reverse();
    steps
}
