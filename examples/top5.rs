//! Ranking w konsoli: cargo run --release --example top5 -- <budżet Ex> <kontakt dla GGG> <folder cache>
use std::path::Path;

use poe2_flipper::{
    api,
    config::Config,
    market::{ItemNames, rank},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [budget, contact, cache] = args.as_slice() else {
        return Err("podaj budżet, kontakt i folder cache".into());
    };
    let config = Config::parse(&std::fs::read_to_string("config.toml")?)?.ranking;
    let hours = api::load_hours(&config, Path::new(cache), contact)?;
    let names = ItemNames::embedded();
    println!("godziny: {}", hours.len());
    for c in rank(&hours, &config, budget.parse()?) {
        println!(
            "{} -> {:?}: kupno {:.3} Ex, sprzedaż {:.3} Ex, marża {:.1}% (min {:.1}%), obrót {:.0} Ex/h",
            names.get(&c.id),
            c.sell_for,
            c.buy_ex,
            c.sell_value_ex,
            c.margin_percent,
            c.worst_margin_percent,
            c.volume_ex_per_hour
        );
    }
    Ok(())
}
