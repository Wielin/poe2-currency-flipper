//! Zrzuty z gry z zaczernionym wszystkim poza oknem giełdy i goldem gracza.
use poe2_flipper::{
    book::Book, config::Config, market::ItemNames, ocr::Reader, rate::Fraction, reading::Reading,
};

fn load(file: &str) -> image::RgbaImage {
    image::open(format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR")))
        .unwrap()
        .to_rgba8()
}

fn reader() -> Reader {
    let config = Config::parse(include_str!("../config.toml")).unwrap();
    Reader::new(&config.ocr.languages).unwrap()
}

fn read(file: &str) -> Reading {
    reader()
        .read(&load(file), &ItemNames::embedded().all())
        .unwrap()
}

fn check(file: &str, want: &str, have: &str, ratio: Fraction, fee: u64) {
    let reading = read(file);
    assert_eq!((reading.want.as_str(), reading.have.as_str()), (want, have));
    assert_eq!(reading.ratio, Some(ratio));
    assert_eq!(reading.fee, Some(fee));
    assert_eq!(reading.player_gold, None);
    assert!(reading.warnings.is_empty(), "{:?}", reading.warnings);
}

#[test]
fn reads_chaos_screenshot() {
    check(
        "chaos.png",
        "Exalted Orb",
        "Chaos Orb",
        Fraction::new(1603, 100),
        120,
    );
}

#[test]
fn reads_divine_screenshot() {
    check(
        "divine.png",
        "Exalted Orb",
        "Divine Orb",
        Fraction::from_integer(372),
        120,
    );
}

#[test]
fn reads_two_line_name_and_single_item_fee() {
    check(
        "soul_core.png",
        "Soul Core of Citaqualotl",
        "Exalted Orb",
        Fraction::new(1, 75),
        850,
    );
}

#[test]
fn reads_single_item_purchase() {
    check(
        "ancient_rib.png",
        "Ancient Rib",
        "Exalted Orb",
        Fraction::new(1, 600),
        1500,
    );
}

/// OCR z Windows sam nie widzi kursu „1 : 7”, bo pomija pojedyncze znaki.
#[test]
fn reads_single_digit_ratio() {
    let reading = read("single_digits.png");
    assert_eq!(reading.want, "Chaos Orb");
    assert_eq!(reading.have, "Greater Body Rune");
    assert_eq!(reading.ratio, Some(Fraction::new(1, 7)));
    assert_eq!(reading.market_ratio, Some(Fraction::new(1, 7)));
    assert_eq!(reading.player_gold, Some(46_627));
    assert!(reading.warnings.is_empty(), "{:?}", reading.warnings);
}

#[test]
fn reads_no_stock_screenshot() {
    let reading = read("no_stock.png");
    assert_eq!(reading.want, "Divine Orb");
    assert_eq!(reading.have, "Farrul's Rune of the Hunt");
    assert_eq!(reading.ratio, None);
    assert_eq!(reading.update().unwrap().value, None);
    assert_eq!(reading.player_gold, Some(46_627));
}

/// Zrzut z listą zasłania ilości i opłatę, ale nazwy, kurs i oferty są widoczne.
#[test]
fn reads_available_trades() {
    let reading = read("trades_full.png");
    assert_eq!(reading.want, "Liquid Despair");
    assert_eq!(reading.have, "Exalted Orb");
    assert_eq!(reading.ratio, Some(Fraction::new(1, 48)));
    assert_eq!(reading.player_gold, Some(313_260));
    let offers = Book::parse("1@48; 2@49; 34@50; 14@51; 4@51,75");
    assert_eq!(reading.update().unwrap().offers, offers);
}

#[test]
fn reads_trades_in_higher_resolution() {
    use image::imageops::{FilterType, resize};
    let image = resize(&load("trades_full.png"), 2560, 1440, FilterType::CatmullRom);
    let reading = reader().read(&image, &ItemNames::embedded().all()).unwrap();
    let offers = Book::parse("1@48; 2@49; 34@50; 14@51; 4@51,75");
    assert_eq!(reading.update().unwrap().offers, offers);
}

#[test]
fn reads_partially_filled_trades() {
    let reading = read("trades_partial.png");
    assert_eq!(reading.want, "Cryptic Key");
    assert_eq!(reading.have, "Vaal Orb");
    assert_eq!(reading.offers, Book::parse("1@80").map(|b| b.recip()));
    assert!(reading.warnings.is_empty(), "{:?}", reading.warnings);
}

/// Ilości i opłata pochodzą z pierwszego zrzutu, a kurs i oferty z drugiego.
#[test]
fn combines_window_with_trades() {
    let (reader, plain) = (reader(), load("ancient_rib.png"));
    let panel = reader.locate(&plain).unwrap();
    let names = ItemNames::embedded();
    let reading = reader
        .read_at(&plain, Some(&load("trades_full.png")), panel, &names.all())
        .unwrap();
    assert_eq!(
        (reading.want.as_str(), reading.fee),
        ("Ancient Rib", Some(1500))
    );
    assert_eq!(reading.ratio, Some(Fraction::new(1, 48)));
    assert_eq!(reading.offers.unwrap().total(), Some(55));
}

/// Dymek „There are no available trades” nie przeszkadza w odczycie.
#[test]
fn reads_missing_trades() {
    let reading = read("trades_none.png");
    assert_eq!(reading.want, "Liquid Despair");
    assert_eq!(reading.have, "Ancient Collarbone");
    assert_eq!((reading.ratio, reading.offers), (None, None));
}

#[test]
fn recognizes_open_trades_only_when_visible() {
    for (file, open) in [
        ("trades_full.png", true),
        ("trades_partial.png", true),
        ("trades_none.png", false),
        ("chaos.png", false),
    ] {
        let (reader, image) = (reader(), load(file));
        let panel = reader.locate(&image).unwrap();
        assert_eq!(panel.covered, open, "{file}");
        assert_eq!(reader.trades_open(&image, panel), Ok(open), "{file}");
        let (x, y) = panel.market_point(&image);
        assert!((600..650).contains(&x) && (185..210).contains(&y), "{file}");
    }
}

#[test]
#[ignore = "jednorazowe przygotowanie plików: MASK_IN=a.webp MASK_OUT=b.png"]
fn mask_screenshot() {
    let mut image = image::open(std::env::var("MASK_IN").unwrap())
        .unwrap()
        .to_rgba8();
    let ui = image.height() as f32 / 1080.0;
    let width = image.width() as f32 / ui;
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let (x, y) = (x as f32 / ui, y as f32 / ui);
        let exchange = (237.0..1018.0).contains(&x) && (110.0..385.0).contains(&y);
        // Pole z goldem w ekwipunku, liczone od prawej krawędzi.
        let gold = (-651.0..-543.0).contains(&(x - width)) && (865.0..895.0).contains(&y);
        if !exchange && !gold {
            *pixel = image::Rgba([0, 0, 0, 255]);
        }
    }
    image.save(std::env::var("MASK_OUT").unwrap()).unwrap();
}
