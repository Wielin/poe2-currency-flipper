//! Odporność OCR: ten sam zrzut w różnych rozdzielczościach.
use poe2_flipper::{config::Config, market::ItemNames, ocr::Reader, rate::exact_text};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::parse(&std::fs::read_to_string("config.toml")?)?;
    let names = ItemNames::embedded();
    let reader = Reader::new(&config.ocr.languages)?;
    for path in std::env::args().skip(1) {
        let source = image::open(&path)?.to_rgba8();
        for height in [1079_u32, 900, 1200, 1440, 2160] {
            let width = source.width() * height / source.height();
            let image = image::imageops::resize(
                &source,
                width,
                height,
                image::imageops::FilterType::CatmullRom,
            );
            match reader.read(&image, &names.all()) {
                Ok(r) => println!(
                    "{height}: {} -> {} {} opłata {:?} {:?}",
                    r.have,
                    r.want,
                    exact_text(r.ratio),
                    r.fee,
                    r.warnings
                ),
                Err(e) => println!("{height}: BŁĄD {e}"),
            }
        }
    }
    Ok(())
}
