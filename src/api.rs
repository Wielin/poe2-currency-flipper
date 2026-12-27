use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::config::RankingConfig;
use crate::market::Hour;

const BASE_URL: &str = "https://web.poecdn.com/api/currency-exchange/poe2";
const HOUR: u64 = 3600;
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Deserialize)]
struct Header {
    next_change_id: u64,
}

/// Pobiera ostatnie zakończone godziny. Są niezmienne, więc każdą ściągamy tylko raz.
pub fn load_hours(
    config: &RankingConfig,
    cache: &Path,
    contact: &str,
) -> Result<Vec<Hour>, String> {
    let contact = contact.trim();
    if contact.is_empty() || contact.chars().any(char::is_control) {
        return Err("Podaj adres kontaktowy. GGG wymaga go w zapytaniach do API.".into());
    }
    std::fs::create_dir_all(cache)
        .map_err(|e| format!("Nie mogę utworzyć folderu na dane: {e}"))?;

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .user_agent(format!(
            "OAuth poe2-flipper/{} (contact: {contact})",
            env!("CARGO_PKG_VERSION")
        ))
        .build()
        .into();

    let ids = closed_hours(now(), config.hours);
    let mut hours = Vec::new();
    let mut last_error = None;
    for id in &ids {
        match load_hour(&agent, *id, cache) {
            Ok(Some(json)) => match Hour::parse(&json, &config.league) {
                Ok(hour) => hours.push(hour),
                Err(e) => last_error = Some(format!("Nieoczekiwany format danych z API: {e}")),
            },
            Ok(None) => {}
            Err(ureq::Error::StatusCode(429)) => {
                return Err(
                    "GGG ograniczyło liczbę zapytań. Spróbuj ponownie za kilka minut.".into(),
                );
            }
            Err(e) => last_error = Some(format!("Błąd pobierania danych: {e}")),
        }
    }
    remove_old(cache, &ids);

    if hours.len() < config.min_hours {
        return Err(
            last_error.unwrap_or_else(|| "API nie ma jeszcze wystarczającej liczby godzin.".into())
        );
    }
    if hours.iter().all(Hour::is_empty) {
        return Err(format!(
            "Brak danych dla ligi „{}”. Sprawdź nazwę w config.toml.",
            config.league
        ));
    }
    Ok(hours)
}

fn load_hour(agent: &ureq::Agent, id: u64, cache: &Path) -> Result<Option<String>, ureq::Error> {
    let path = cache.join(format!("{id}.json"));
    if let Ok(json) = std::fs::read_to_string(&path)
        && is_closed(&json, id)
    {
        return Ok(Some(json));
    }
    let json = agent
        .get(format!("{BASE_URL}/{id}"))
        .call()?
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_string()?;
    if !is_closed(&json, id) {
        return Ok(None);
    }
    std::fs::write(&path, &json)?;
    Ok(Some(json))
}

/// API zwraca ten sam identyfikator, gdy godzina nie jest jeszcze dostępna.
fn is_closed(json: &str, id: u64) -> bool {
    serde_json::from_str::<Header>(json).is_ok_and(|h| h.next_change_id > id)
}

fn closed_hours(now: u64, count: usize) -> Vec<u64> {
    let current = now - now % HOUR;
    (1..=count as u64)
        .map(|back| current - back * HOUR)
        .collect()
}

fn remove_old(cache: &Path, keep: &[u64]) {
    let Ok(entries) = std::fs::read_dir(cache) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<u64>().ok());
        if id.is_some_and(|id| !keep.contains(&id)) {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_only_for_closed_hours() {
        assert_eq!(
            closed_hours(1_798_393_052, 2),
            [1_798_387_200, 1_798_383_600]
        );
        assert_eq!(closed_hours(1_798_390_800, 1), [1_798_387_200]);
    }

    #[test]
    fn detects_unfinished_hour() {
        assert!(is_closed(r#"{"next_change_id":7200,"markets":[]}"#, 3600));
        assert!(!is_closed(r#"{"next_change_id":3600,"markets":[]}"#, 3600));
        assert!(!is_closed("uszkodzony plik", 3600));
    }
}
