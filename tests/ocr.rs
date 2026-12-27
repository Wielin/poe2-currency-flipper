//! Zrzuty z gry z zaczernionym wszystkim poza oknem giełdy.
use poe2_flipper::{config::Config, market::ItemNames, ocr::Reader, rate::Fraction};

fn check(file: &str, want: &str, have: &str, ratio: Fraction, fee: u64) {
    let config = Config::parse(include_str!("../config.toml")).unwrap();
    let image = image::open(format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR")))
        .unwrap()
        .to_rgba8();
    let reading = Reader::new(&config.ocr.languages)
        .unwrap()
        .read(&image, &ItemNames::embedded().all())
        .unwrap();
    assert_eq!((reading.want.as_str(), reading.have.as_str()), (want, have));
    assert_eq!(reading.ratio, ratio);
    assert_eq!(reading.fee, Some(fee));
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

#[test]
#[ignore = "jednorazowe przygotowanie plików: MASK_IN=a.webp MASK_OUT=b.png"]
fn mask_screenshot() {
    let mut image = image::open(std::env::var("MASK_IN").unwrap())
        .unwrap()
        .to_rgba8();
    let ui = image.height() as f32 / 1080.0;
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        let (x, y) = (x as f32 / ui, y as f32 / ui);
        if !(237.0..1018.0).contains(&x) || !(110.0..350.0).contains(&y) {
            *pixel = image::Rgba([0, 0, 0, 255]);
        }
    }
    image.save(std::env::var("MASK_OUT").unwrap()).unwrap();
}
