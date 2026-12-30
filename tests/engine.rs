use poe2_flipper::book::Book;
use poe2_flipper::config::Fees;
use poe2_flipper::engine::{Budget, Currency, Prices, RouteResult, evaluate};
use poe2_flipper::rate::{Fraction, format_fraction, parse_positive};

const FEES: Fees = Fees {
    exalted: 120,
    chaos: 160,
    divine: 800,
};

fn p(text: &str) -> Option<Book> {
    Some(parse_positive(text).unwrap().into())
}

fn offers(text: &str) -> Option<Book> {
    Some(Book::parse(text).unwrap())
}

fn control_prices() -> Prices {
    Prices {
        item_cost_ex: p("30"),
        item_sells_divine: p("0,11"),
        divine_sells_ex: p("300"),
        ..Prices::default()
    }
}

fn budget(exalted: u64, gold: Option<u64>) -> Budget {
    Budget {
        exalted: Some(exalted),
        gold,
        ..Budget::default()
    }
}

fn full(results: &[RouteResult]) -> &RouteResult {
    results.iter().find(|r| r.realized).unwrap()
}

fn stay(results: &[RouteResult]) -> &RouteResult {
    results.iter().find(|r| !r.realized).unwrap()
}

#[test]
fn control_case_from_prompt() {
    let results = evaluate(&control_prices(), 200, &FEES, budget(3000, None));
    let route = full(&results);
    let got: Vec<_> = route.steps.iter().map(|s| (s.receive, s.gold)).collect();
    assert_eq!(got, [(100, 20_000), (11, 8_800), (3300, 396_000)]);
    assert_eq!(route.gold, 424_800);
    assert_eq!(route.unspent, 0);
    assert_eq!(route.profit_ex(), Fraction::from_integer(300));
    assert_eq!(route.profit_percent(), Some(Fraction::from_integer(10)));
    assert_eq!(
        format_fraction(route.profit_per_100k_gold().unwrap(), 2),
        "70,62"
    );
    assert_eq!(
        route.path(),
        [
            Currency::Exalted,
            Currency::Item,
            Currency::Divine,
            Currency::Exalted
        ]
    );
}

#[test]
fn staying_in_divine_skips_the_expensive_step() {
    let results = evaluate(&control_prices(), 200, &FEES, budget(3000, None));
    let route = stay(&results);
    assert_eq!(route.gold, 28_800);
    assert_eq!(route.profit_ex(), Fraction::from_integer(300));
    assert!(
        !results[0].realized,
        "tańszy w goldzie wariant ma być pierwszy"
    );
}

#[test]
fn buys_only_items_that_will_be_used() {
    let results = evaluate(&control_prices(), 200, &FEES, budget(3150, None));
    let route = full(&results);
    assert_eq!(route.steps[0].receive, 100);
    assert_eq!((route.spent, route.unspent), (3000, 150));
    assert_eq!(route.profit_ex(), Fraction::from_integer(300));
}

#[test]
fn gold_budget_limits_each_variant_separately() {
    let results = evaluate(&control_prices(), 200, &FEES, budget(3000, Some(200_000)));
    let route = full(&results);
    assert_eq!(route.steps[1].receive, 5);
    assert!(route.gold <= 200_000);
    assert_eq!(stay(&results).steps[1].receive, 11);
}

#[test]
fn binary_search_matches_brute_force() {
    let prices = Prices {
        item_cost_ex: p("7/3"),
        item_sells_chaos: p("0,17"),
        chaos_sells_ex: p("16,03"),
        ..Prices::default()
    };
    for gold in (0..60_000).step_by(1_700) {
        let limited = evaluate(&prices, 37, &FEES, budget(400, Some(gold)));
        for realized in [true, false] {
            let got = limited.iter().find(|r| r.realized == realized).unwrap();
            let best = (0..=400)
                .map(|ex| evaluate(&prices, 37, &FEES, budget(ex, None)))
                .filter_map(|rs| rs.into_iter().find(|r| r.realized == realized))
                .filter(|r| r.gold <= i128::from(gold))
                .map(|r| r.spent)
                .max()
                .unwrap();
            assert_eq!(got.spent, best, "gold={gold} realized={realized}");
        }
    }
}

#[test]
fn steps_never_use_more_than_available() {
    let prices = Prices {
        item_cost_ex: p("1:3"),
        item_cost_divine: p("1/1100"),
        item_cost_chaos: p("0,021"),
        item_sells_ex: p("0,4"),
        item_sells_divine: p("1/977"),
        item_sells_chaos: p("0,023"),
        divine_sells_ex: p("372"),
        chaos_sells_ex: p("1475:92"),
    };
    for amount in 0..700 {
        let budget = Budget {
            exalted: Some(amount),
            divine: Some(amount),
            chaos: Some(amount),
            gold: None,
        };
        for route in evaluate(&prices, 5, &FEES, budget) {
            assert!(route.spent <= i128::from(amount));
            assert_eq!(route.spent + route.unspent, i128::from(amount));
            for pair in route.steps.windows(2) {
                assert_eq!(pair[0].receive, pair[1].pay);
            }
        }
    }
}

#[test]
fn losing_and_empty_routes_go_last() {
    let mut prices = control_prices();
    prices.item_sells_ex = p("25");
    prices.item_sells_chaos = p("0,001");
    prices.chaos_sells_ex = p("16");
    let results = evaluate(&prices, 200, &FEES, budget(3000, None));
    assert_eq!(results.len(), 5);
    assert!(results[2].is_loss());
    assert!(results[3].is_empty() && results[4].is_empty());
    assert_eq!(results[3].profit_percent(), None);
}

#[test]
fn missing_prices_skip_routes() {
    assert!(evaluate(&Prices::default(), 1, &FEES, budget(100, None)).is_empty());
    let only_buy = Prices {
        item_cost_ex: p("30"),
        ..Prices::default()
    };
    assert!(evaluate(&only_buy, 1, &FEES, budget(100, None)).is_empty());
}

#[test]
fn fees_match_screenshots() {
    assert_eq!(1475 * FEES.exalted, 177_000);
    assert_eq!(372 * FEES.exalted, 44_640);
}

fn all_prices() -> Prices {
    Prices {
        item_cost_ex: p("30"),
        item_cost_divine: p("0,1"),
        item_cost_chaos: p("2"),
        item_sells_ex: p("33"),
        item_sells_divine: p("0,11"),
        item_sells_chaos: p("2,2"),
        divine_sells_ex: p("300"),
        chaos_sells_ex: p("16"),
    }
}

#[test]
fn chaos_and_divine_purchases_use_their_own_budget() {
    use Currency::*;
    let budget = Budget {
        divine: Some(10),
        chaos: Some(205),
        ..Budget::default()
    };
    let results = evaluate(&all_prices(), 200, &FEES, budget);
    assert_eq!(results.len(), 8);
    let route = |path: &[Currency]| results.iter().find(|r| r.path() == path).unwrap();

    let direct = route(&[Chaos, Item, Exalted]);
    assert_eq!((direct.spent, direct.unspent), (204, 1));
    assert_eq!(direct.steps[1].receive, 102 * 33);
    assert_eq!(
        direct.profit_ex(),
        Fraction::from_integer(102 * 33 - 204 * 16)
    );
    assert!(direct.realized);

    // Powrót na walutę startową: 100 szt. za 10 Divine, sprzedane za 11 Divine.
    let round_trip = route(&[Divine, Item, Divine]);
    assert!(round_trip.realized);
    assert_eq!(round_trip.profit_ex(), Fraction::from_integer(300));
    assert_eq!(
        round_trip.profit_percent(),
        Some(Fraction::from_integer(10))
    );
    assert_eq!(round_trip.gold, 100 * 200 + 11 * 800);

    assert!(!route(&[Chaos, Item, Divine]).realized);
    assert!(route(&[Chaos, Item, Divine, Exalted]).realized);
}

#[test]
fn start_currency_needs_budget_price_and_rate() {
    let chaos = Budget {
        chaos: Some(200),
        ..Budget::default()
    };
    let count = |prices: &Prices, budget| evaluate(prices, 200, &FEES, budget).len();
    assert_eq!(count(&all_prices(), Budget::default()), 0);
    assert_eq!(count(&all_prices(), chaos), 4);
    let mut prices = all_prices();
    prices.chaos_sells_ex = None;
    assert_eq!(count(&prices, chaos), 0);
    let mut prices = all_prices();
    prices.item_cost_chaos = None;
    assert_eq!(count(&prices, chaos), 0);
}

#[test]
fn gold_limits_chaos_purchases() {
    let budget = Budget {
        chaos: Some(200),
        gold: Some(50_000),
        ..Budget::default()
    };
    for route in evaluate(&all_prices(), 200, &FEES, budget) {
        assert!(route.gold <= 50_000 && !route.is_empty());
    }
}

#[test]
fn moves_to_the_next_offer_when_stock_runs_out() {
    let prices = Prices {
        item_cost_ex: offers("1@48; 2@49; 34@50"),
        item_sells_ex: p("60"),
        ..Prices::default()
    };
    let results = evaluate(&prices, 100, &FEES, budget(1000, None));
    let route = &results[0];
    // 48 + 2 * 49 + 17 * 50 = 996
    assert_eq!((route.spent, route.unspent), (996, 4));
    let parts: Vec<_> = route.steps[0]
        .fills
        .iter()
        .map(|f| (f.receive, f.pay))
        .collect();
    assert_eq!(parts, [(1, 48), (2, 98), (17, 850)]);
    assert_eq!(route.profit_ex(), Fraction::from_integer(20 * 60 - 996));
    assert!(!route.limited_by_offers);
}

#[test]
fn stops_when_offers_end_or_stop_paying_off() {
    let mut prices = Prices {
        item_cost_ex: offers("1@48; 2@49; 34@50"),
        item_sells_ex: p("60"),
        ..Prices::default()
    };
    let rich = budget(100_000, None);
    let spent = |prices: &Prices| {
        let route = evaluate(prices, 100, &FEES, rich).remove(0);
        assert!(route.limited_by_offers);
        (route.steps[0].receive, route.spent)
    };
    assert_eq!(spent(&prices), (37, 48 + 98 + 34 * 50));
    // Trzecia oferta kosztuje więcej, niż da się odzyskać.
    prices.item_sells_ex = p("49,5");
    assert_eq!(spent(&prices), (3, 146));
    // Ogranicza sprzedaż: kupujący mają tylko 300 Ex, a potem płacą za mało.
    prices.item_sells_ex = offers("300@60; 5000@40");
    assert_eq!(spent(&prices), (5, 246));
}

/// Wybrana kwota ma być praktycznie tak dobra jak najlepsza ze wszystkich możliwych.
#[test]
fn depth_choice_is_close_to_brute_force() {
    let prices = Prices {
        item_cost_ex: offers("7@7; 20@7,5; 50@8,25; 90@10"),
        item_sells_chaos: offers("9@0,63; 12@0,6; 40@0,5"),
        chaos_sells_ex: offers("150@16; 200@15,5; 900@14"),
        ..Prices::default()
    };
    for gold in [None, Some(30_000), Some(60_000)] {
        let got = evaluate(&prices, 37, &FEES, budget(1200, gold));
        for realized in [true, false] {
            let best = (1..=1200)
                .flat_map(|ex| evaluate(&prices, 37, &FEES, budget(ex, gold)))
                .filter(|r| r.realized == realized)
                .map(|r| r.profit_ex())
                .max()
                .unwrap();
            let got = got.iter().find(|r| r.realized == realized).unwrap();
            assert!(gold.is_none_or(|g| got.gold <= i128::from(g)));
            // Różnica bierze się tylko z zaokrągleń do całych sztuk, tu najwyżej jeden Chaos.
            let gap = best - got.profit_ex();
            assert!(
                gap <= Fraction::from_integer(16),
                "{gold:?} {realized} {gap}"
            );
        }
    }
}
