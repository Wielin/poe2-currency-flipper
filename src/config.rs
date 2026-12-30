use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub fees: Fees,
    pub ranking: RankingConfig,
    pub app: AppConfig,
    pub ocr: OcrConfig,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fees {
    pub exalted: u64,
    pub chaos: u64,
    pub divine: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankingConfig {
    pub league: String,
    pub hours: usize,
    pub min_hours: usize,
    pub top: usize,
    pub min_volume_ex: f64,
    pub max_margin_percent: f64,
    pub volume_share_percent: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    pub stale_minutes: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OcrConfig {
    pub hotkey: String,
    pub approve_hotkey: String,
    pub reject_hotkey: String,
    pub window_title: String,
    /// Czy skrót ma sam najechać kursorem na Market Ratio, żeby odczytać oferty i ich zapas.
    #[serde(default = "enabled")]
    pub read_trades: bool,
    pub languages: Vec<String>,
}

fn enabled() -> bool {
    true
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// Szuka `config.toml` w bieżącym folderze, a potem w górę od pliku .exe.
    pub fn load() -> Result<(Self, PathBuf), String> {
        let exe = std::env::current_exe().ok();
        let dir = std::iter::once(PathBuf::from("."))
            .chain(
                exe.iter()
                    .flat_map(|e| e.ancestors().skip(1))
                    .map(Path::to_path_buf),
            )
            .find(|dir| dir.join("config.toml").is_file())
            .ok_or("Nie znalazłem pliku config.toml obok programu.")?;
        let text = std::fs::read_to_string(dir.join("config.toml"))
            .map_err(|e| format!("Nie mogę odczytać config.toml: {e}"))?;
        let config = Self::parse(&text).map_err(|e| format!("Błąd w config.toml: {e}"))?;
        Ok((config, dir))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn shipped_config_is_valid() {
        super::Config::parse(include_str!("../config.toml")).unwrap();
    }
}
