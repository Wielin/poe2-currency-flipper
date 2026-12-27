//! Ranking z zapisanych odpowiedzi API: cargo run --example rank_files -- <budżet Ex> <pliki...>
use poe2_flipper::config::Config;
use poe2_flipper::market::{Hour, ItemNames, rank};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let budget = args.next().ok_or("podaj budżet w Ex")?.parse()?;
    let config = Config::parse(&std::fs::read_to_string("config.toml")?)?.ranking;
    let hours = args
        .map(|path| {
            Ok(Hour::parse(
                &std::fs::read_to_string(path)?,
                &config.league,
            )?)
        })
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    let names = ItemNames::embedded();
    for c in rank(&hours, &config, budget) {
        println!(
            "{:<32} -> {:<8} kupno {:>9.3} Ex  sprzedaż {:>9.3} Ex  marża {:>5.1}% (min {:>5.1}%)  obrót {:>8.0} Ex/h  ~{:.0} Ex",
            names.get(&c.id),
            format!("{:?}", c.sell_for),
            c.buy_ex,
            c.sell_value_ex,
            c.margin_percent,
            c.worst_margin_percent,
            c.volume_ex_per_hour,
            c.estimated_profit_ex
        );
    }
    Ok(())
}
