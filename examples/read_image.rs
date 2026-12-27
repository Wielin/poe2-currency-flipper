//! Odczyt giełdy z pliku graficznego: cargo run --example read_image -- <pliki...>
use poe2_flipper::{config::Config, market::ItemNames, ocr::Reader};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::parse(&std::fs::read_to_string("config.toml")?)?;
    let reader = Reader::new(&config.ocr.languages)?;
    let names = ItemNames::embedded();
    for path in std::env::args().skip(1) {
        let image = image::open(&path)?.to_rgba8();
        let start = std::time::Instant::now();
        let reading = reader.read(&image, &names.all());
        println!(
            "{path} ({:?})\n{reading:#?}\n{:#?}",
            start.elapsed(),
            reading.as_ref().map(|r| r.update())
        );
    }
    Ok(())
}
