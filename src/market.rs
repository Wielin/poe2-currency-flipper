use std::collections::{BTreeSet, HashMap};

use serde::Deserialize;

use crate::config::RankingConfig;
use crate::engine::Currency;

const EXALTED: &str = "Metadata/Items/Currency/CurrencyAddModToRare";
const CHAOS: &str = "Metadata/Items/Currency/CurrencyRerollRare";
const DIVINE: &str = "Metadata/Items/Currency/CurrencyModValues";

#[derive(Debug, Deserialize)]
struct RawHour {
    markets: Vec<RawMarket>,
}

#[derive(Debug, Deserialize)]
struct RawMarket {
    league: String,
    market_pair: (String, String),
    volume_traded: HashMap<String, u64>,
}

/// Obroty jednej ligi w jednej zakończonej godzinie: `volumes[a][b] = (sztuki a, sztuki b)`.
#[derive(Debug, Default)]
pub struct Hour {
    volumes: HashMap<String, HashMap<String, (f64, f64)>>,
}

impl Hour {
    pub fn parse(json: &str, league: &str) -> serde_json::Result<Self> {
        let raw: RawHour = serde_json::from_str(json)?;
        let mut hour = Self::default();
        for market in raw.markets.into_iter().filter(|m| m.league == league) {
            let (a, b) = market.market_pair;
            let volume = |id: &str| market.volume_traded.get(id).copied().unwrap_or(0) as f64;
            let (qa, qb) = (volume(&a), volume(&b));
            if qa > 0.0 && qb > 0.0 {
                hour.insert(&a, &b, (qa, qb));
                hour.insert(&b, &a, (qb, qa));
            }
        }
        Ok(hour)
    }

    pub fn is_empty(&self) -> bool {
        self.volumes.is_empty()
    }

    fn insert(&mut self, a: &str, b: &str, volume: (f64, f64)) {
        self.volumes
            .entry(a.to_owned())
            .or_default()
            .insert(b.to_owned(), volume);
    }

    /// Średnia cena jednej sztuki `item` w `currency` i obrót liczony w `currency`.
    fn price(&self, item: &str, currency: &str) -> Option<(f64, f64)> {
        let (items, paid) = self.volumes.get(item)?.get(currency)?;
        Some((paid / items, *paid))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub sell_for: Currency,
    pub buy_ex: f64,
    pub sell_value_ex: f64,
    pub margin_percent: f64,
    pub worst_margin_percent: f64,
    pub volume_ex_per_hour: f64,
    pub hours: usize,
    /// Szacunek bez opłat w goldzie, ograniczony budżetem i udziałem w obrocie.
    pub estimated_profit_ex: f64,
}

/// Typuje przedmioty do sprawdzenia w grze. Dla każdego zostaje lepsza z tras Divine/Chaos.
pub fn rank(hours: &[Hour], config: &RankingConfig, budget_ex: u64) -> Vec<Candidate> {
    let items: BTreeSet<&str> = hours
        .iter()
        .flat_map(|h| h.volumes.keys())
        .map(String::as_str)
        .filter(|id| ![EXALTED, CHAOS, DIVINE].contains(id))
        .collect();

    let mut found: Vec<Candidate> = items
        .into_iter()
        .filter_map(|id| {
            [(DIVINE, Currency::Divine), (CHAOS, Currency::Chaos)]
                .into_iter()
                .filter_map(|(target, name)| candidate(hours, id, target, name, config, budget_ex))
                .max_by(|a, b| a.estimated_profit_ex.total_cmp(&b.estimated_profit_ex))
        })
        .collect();
    found.sort_by(|a, b| b.estimated_profit_ex.total_cmp(&a.estimated_profit_ex));
    found.truncate(config.top);
    found
}

fn candidate(
    hours: &[Hour],
    id: &str,
    target: &str,
    sell_for: Currency,
    config: &RankingConfig,
    budget_ex: u64,
) -> Option<Candidate> {
    let (mut buys, mut sells, mut margins, mut volumes) = (vec![], vec![], vec![], vec![]);
    for hour in hours {
        let (Some((buy, buy_volume)), Some((sell, sell_volume)), Some((target_ex, _))) = (
            hour.price(id, EXALTED),
            hour.price(id, target),
            hour.price(target, EXALTED),
        ) else {
            continue;
        };
        let sell_ex = sell * target_ex;
        buys.push(buy);
        sells.push(sell_ex);
        margins.push(sell_ex / buy - 1.0);
        volumes.push(buy_volume.min(sell_volume * target_ex));
    }
    if margins.len() < config.min_hours.max(1) {
        return None;
    }

    let worst = margins.iter().copied().fold(f64::INFINITY, f64::min);
    let margin = median(&mut margins);
    let volume = median(&mut volumes);
    let accepted = worst > 0.0
        && margin * 100.0 <= config.max_margin_percent
        && volume >= config.min_volume_ex;
    if !accepted {
        return None;
    }
    let position = (budget_ex as f64).min(volume * config.volume_share_percent / 100.0);
    Some(Candidate {
        id: id.to_owned(),
        sell_for,
        buy_ex: median(&mut buys),
        sell_value_ex: median(&mut sells),
        margin_percent: margin * 100.0,
        worst_margin_percent: worst * 100.0,
        volume_ex_per_hour: volume,
        hours: margins.len(),
        estimated_profit_ex: position * margin,
    })
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len() % 2 == 1 {
        values[middle]
    } else {
        (values[middle - 1] + values[middle]) / 2.0
    }
}

/// Nazwy z gry dla identyfikatorów z API.
pub struct ItemNames(HashMap<String, String>);

impl ItemNames {
    pub fn embedded() -> Self {
        let json = include_str!("../assets/item_names.json");
        Self(serde_json::from_str(json).expect("assets/item_names.json jest poprawnym JSON-em"))
    }

    pub fn get<'a>(&'a self, id: &'a str) -> &'a str {
        self.0
            .get(id)
            .map_or_else(|| id.rsplit('/').next().unwrap_or(id), String::as_str)
    }

    /// Nazwy bez powtórzeń, alfabetycznie.
    pub fn all(&self) -> Vec<&str> {
        self.0
            .values()
            .map(String::as_str)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: &str = "Metadata/Items/X";
    const Y: &str = "Metadata/Items/Y";

    fn config() -> RankingConfig {
        RankingConfig {
            league: "L".into(),
            hours: 3,
            min_hours: 2,
            top: 5,
            min_volume_ex: 1000.0,
            max_margin_percent: 100.0,
            volume_share_percent: 10.0,
        }
    }

    fn hour(markets: &[(&str, u64, &str, u64)]) -> Hour {
        let markets: Vec<_> = markets
            .iter()
            .map(|(a, qa, b, qb)| {
                serde_json::json!({
                    "league": "L",
                    "market_pair": [a, b],
                    "volume_traded": { *a: qa, *b: qb },
                })
            })
            .collect();
        Hour::parse(&serde_json::json!({ "markets": markets }).to_string(), "L").unwrap()
    }

    fn good_hour() -> Hour {
        hour(&[
            (X, 1000, EXALTED, 30_000),
            (DIVINE, 110, X, 1000),
            (DIVINE, 100, EXALTED, 30_000),
        ])
    }

    #[test]
    fn computes_margin_from_both_markets() {
        let result = rank(&[good_hour(), good_hour()], &config(), 1000);
        assert_eq!(result.len(), 1);
        let c = &result[0];
        assert_eq!(
            (c.id.as_str(), c.sell_for, c.hours),
            (X, Currency::Divine, 2)
        );
        assert!((c.margin_percent - 10.0).abs() < 1e-9);
        assert!((c.volume_ex_per_hour - 30_000.0).abs() < 1e-9);
        assert!((c.estimated_profit_ex - 100.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_single_hour_thin_and_absurd_markets() {
        assert!(rank(&[good_hour()], &config(), 1000).is_empty());
        let absurd = || {
            hour(&[
                (Y, 1000, EXALTED, 8_000),
                (Y, 10, DIVINE, 300),
                (DIVINE, 100, EXALTED, 30_000),
            ])
        };
        assert!(rank(&[absurd(), absurd()], &config(), 1000).is_empty());
        let mut strict = config();
        strict.min_volume_ex = 50_000.0;
        assert!(rank(&[good_hour(), good_hour()], &strict, 1000).is_empty());
    }

    #[test]
    fn rejects_items_that_lost_money_in_any_hour() {
        let bad = hour(&[
            (X, 1000, EXALTED, 40_000),
            (DIVINE, 110, X, 1000),
            (DIVINE, 100, EXALTED, 30_000),
        ]);
        assert!(rank(&[good_hour(), good_hour(), bad], &config(), 1000).is_empty());
    }

    #[test]
    fn ignores_other_leagues_and_zero_volume() {
        let json = serde_json::json!({ "markets": [
            { "league": "Inna", "market_pair": [X, EXALTED], "volume_traded": { X: 1, EXALTED: 1 } },
            { "league": "L", "market_pair": [X, EXALTED], "volume_traded": { X: 0, EXALTED: 0 } },
        ]});
        assert!(Hour::parse(&json.to_string(), "L").unwrap().is_empty());
    }

    #[test]
    fn knows_names_from_the_game() {
        let names = ItemNames::embedded();
        assert_eq!(names.get(EXALTED), "Exalted Orb");
        assert_eq!(names.get(CHAOS), "Chaos Orb");
        assert_eq!(names.get(DIVINE), "Divine Orb");
        assert_eq!(names.get("Metadata/Items/Nowy"), "Nowy");
    }
}
