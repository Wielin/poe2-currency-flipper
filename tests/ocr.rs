//! Zrzuty z gry z zaczernionym wszystkim poza oknem giełdy i goldem gracza.
use poe2_flipper::{
    config::Config, market::ItemNames, ocr::Reader, rate::Fraction, reading::Reading,
};

fn read(file: &str) -> Reading {
    let config = Config::parse(include_str!("../config.toml")).unwrap();
    let image = image::open(format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR")))
        .unwrap()
        .to_rgba8();
    Reader::new(&config.ocr.languages)
        .unwrap()
        .read(&image, &ItemNames::embedded().all())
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
        let exchange = (237.0..1018.0).contains(&x) && (110.0..350.0).contains(&y);
        // Pole z goldem w ekwipunku, liczone od prawej krawędzi.
        let gold = (-651.0..-543.0).contains(&(x - width)) && (865.0..895.0).contains(&y);
        if !exchange && !gold {
            *pixel = image::Rgba([0, 0, 0, 255]);
        }
    }
    image.save(std::env::var("MASK_OUT").unwrap()).unwrap();
}
