use crate::book::{Book, Level};
use crate::rate::{Fraction, exact_text, parse_positive};

const EXALTED: &str = "Exalted Orb";
const CHAOS: &str = "Chaos Orb";
const DIVINE: &str = "Divine Orb";
const MIN_SIMILARITY: f32 = 0.8;

/// Lista ofert spod Market Ratio, od najlepszej. Zapas jest w sztukach „I want”.
#[derive(Debug, Default)]
pub struct Trades {
    pub levels: Vec<Level>,
    /// `false`: dalszego wiersza nie dało się odczytać.
    pub complete: bool,
}

/// Surowe pola z OCR. Nazwy pochodzą z kilku powiększeń.
#[derive(Debug, Default)]
pub struct RawReading {
    pub want_names: Vec<String>,
    pub have_names: Vec<String>,
    pub order_ratio: Option<Fraction>,
    pub market_ratio: Option<Fraction>,
    /// `None`, gdy listy ofert nie było na zrzucie.
    pub trades: Option<Trades>,
    /// Gra pokazuje „No Stock” zamiast kursu rynkowego.
    pub no_stock: bool,
    pub want_count: Option<u64>,
    pub have_count: Option<u64>,
    pub gold: Option<u64>,
    /// Gold gracza z panelu ekwipunku.
    pub player_gold: Option<u64>,
}

/// Odczyt okna giełdy. Kursy oznaczają, ile „I want” przypada na jedno „I have”.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    pub want: String,
    pub have: String,
    /// `None` oznacza brak ofert („No Stock”).
    pub ratio: Option<Fraction>,
    pub market_ratio: Option<Fraction>,
    /// Oferty z zapasem; `None`, gdy zapas jest nieznany.
    pub offers: Option<Book>,
    /// Gold za jedną otrzymaną sztukę.
    pub fee: Option<u64>,
    /// Gold gracza; `None`, gdy ekwipunek jest zamknięty albo nieczytelny.
    pub player_gold: Option<u64>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PriceField {
    ItemCostEx,
    ItemCostDivine,
    ItemCostChaos,
    ItemSellsEx,
    ItemSellsDivine,
    ItemSellsChaos,
    DivineSellsEx,
    ChaosSellsEx,
}

/// Co wpisać do formularza po zatwierdzeniu odczytu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    /// `None` dla kursów Divine i Chaos.
    pub item: Option<String>,
    pub field: PriceField,
    /// `None` czyści zapisany kurs, bo nie ma żadnych ofert.
    pub value: Option<Fraction>,
    /// Oferty z zapasem w tym samym kierunku co `value`.
    pub offers: Option<Book>,
    pub item_fee: Option<u64>,
}

impl RawReading {
    pub fn interpret(self, item_names: &[&str]) -> Result<Reading, String> {
        let name = |texts: &[String], side: &str| {
            best_name(texts, item_names)
                .map(str::to_owned)
                .ok_or_else(|| {
                    format!(
                        "Nie rozpoznałem nazwy w polu „{side}” (OCR: {}).",
                        texts.join(" | ")
                    )
                })
        };
        let want = name(&self.want_names, "I want")?;
        let have = name(&self.have_names, "I have")?;
        if self.no_stock {
            // Kurs zlecenia to wtedy tylko domyślne 1 : 1 albo własna propozycja gracza.
            return Ok(Reading {
                want,
                have,
                ratio: None,
                market_ratio: None,
                offers: None,
                fee: fee_per_unit(self.gold, self.want_count),
                player_gold: self.player_gold,
                warnings: vec![
                    "Brak ofert (No Stock). Zatwierdzenie wyczyści zapisany kurs.".into(),
                ],
            });
        }
        // Kurs zlecenia zależy od wpisanych ilości, więc wycena Divine i Chaos woli kurs rynkowy.
        let is_rate = want == EXALTED && !is_item(&have);
        let (preferred, fallback) = if is_rate {
            (self.market_ratio, self.order_ratio)
        } else {
            (self.order_ratio, self.market_ratio)
        };
        let mut warnings = Vec::new();
        let offers = self
            .trades
            .and_then(|trades| known_offers(trades, self.market_ratio, &mut warnings));
        // Lista mówi, co da się wymienić od ręki, więc jest ważniejsza od obu kursów z okna.
        let listed = offers.as_ref().map(Book::best);
        let ratio = listed
            .or(preferred)
            .or(fallback)
            .ok_or("Nie odczytałem kursu. Zrób odczyt jeszcze raz albo wpisz go ręcznie.")?;

        if listed.is_none() && preferred.is_none() {
            let message = if is_rate {
                "Nie odczytałem kursu rynkowego, pokazuję kurs zlecenia."
            } else {
                "Nie odczytałem kursu zlecenia, pokazuję kurs rynkowy."
            };
            warnings.push(message.into());
        }
        // Ilości w oknie wynikają z kursu zlecenia, także gdy zapisujemy kurs rynkowy.
        let order = self.order_ratio.unwrap_or(ratio);
        if let Some(market) = self.market_ratio
            && !within_percent(order, market, 10)
        {
            warnings.push("Kurs zlecenia odbiega od rynkowego o ponad 10%.".into());
        }
        if let (Some(want), Some(have)) = (self.want_count, self.have_count)
            // Przy małych ilościach samo zaokrąglenie do całych sztuk psuje porównanie.
            && have >= 20
            && !within_percent(Fraction::new(want.into(), have.into()), order, 10)
        {
            warnings.push("Ilości nie pasują do kursu. Sprawdź odczyt.".into());
        }
        let want_count = self
            .want_count
            .or_else(|| small_count(self.have_count?, order));
        let fee = fee_per_unit(self.gold, want_count);
        if fee.is_none() && !is_item(&have) && is_item(&want) {
            warnings.push(
                "Nie ustaliłem opłaty w goldzie za sztukę. Wpisz w grze ilość co najmniej 10 i powtórz odczyt albo podaj opłatę ręcznie."
                    .into(),
            );
        }
        Ok(Reading {
            want,
            have,
            ratio: Some(ratio),
            market_ratio: self.market_ratio,
            offers,
            fee,
            player_gold: self.player_gold,
            warnings,
        })
    }
}

impl Reading {
    /// Kurs zapisany tak jak w grze: „1 : 600” albo „16,03 : 1”.
    pub fn ratio_text(&self) -> String {
        match self.ratio {
            None => "brak ofert".into(),
            Some(ratio) if ratio < Fraction::from_integer(1) => {
                format!("1 : {}", exact_text(ratio.recip()))
            }
            Some(ratio) => format!("{} : 1", exact_text(ratio)),
        }
    }

    pub fn update(&self) -> Result<Update, String> {
        use PriceField::*;
        let (want, have) = (self.want.as_str(), self.have.as_str());
        let purchase = |field| Update {
            item: Some(self.want.clone()),
            field,
            value: self.ratio.map(|r| r.recip()),
            offers: self.offers.as_ref().map(Book::recip),
            item_fee: self.fee,
        };
        let sale = |field| Update {
            item: Some(self.have.clone()),
            field,
            value: self.ratio,
            offers: self.offers.clone(),
            item_fee: None,
        };
        let rate = |field| Update {
            item: None,
            field,
            value: self.ratio,
            offers: self.offers.clone(),
            item_fee: None,
        };
        match (want, have) {
            (EXALTED, DIVINE) => Ok(rate(DivineSellsEx)),
            (EXALTED, CHAOS) => Ok(rate(ChaosSellsEx)),
            (item, EXALTED) if is_item(item) => Ok(purchase(ItemCostEx)),
            (item, DIVINE) if is_item(item) => Ok(purchase(ItemCostDivine)),
            (item, CHAOS) if is_item(item) => Ok(purchase(ItemCostChaos)),
            (EXALTED, item) if is_item(item) => Ok(sale(ItemSellsEx)),
            (DIVINE, item) if is_item(item) => Ok(sale(ItemSellsDivine)),
            (CHAOS, item) if is_item(item) => Ok(sale(ItemSellsChaos)),
            _ => Err(format!(
                "Para „{have} > {want}” nie należy do żadnej z liczonych tras."
            )),
        }
    }
}

/// Odrzuca listę, która nie zgadza się z kursem rynkowym, i ostrzega o niepełnej.
fn known_offers(
    trades: Trades,
    market: Option<Fraction>,
    warnings: &mut Vec<String>,
) -> Option<Book> {
    let count = trades.levels.len();
    let offers = Book::new(trades.levels)
        .filter(|offers| market.is_none_or(|market| market == offers.best()));
    if offers.is_none() {
        warnings.push("Nie odczytałem listy ofert, więc nie znam zapasu.".into());
    } else if !trades.complete {
        warnings.push(format!(
            "Nie odczytałem całej listy ofert. Liczę tylko pierwsze: {count}."
        ));
    }
    offers
}

fn is_item(name: &str) -> bool {
    ![EXALTED, CHAOS, DIVINE].contains(&name)
}

fn fee_per_unit(gold: Option<u64>, count: Option<u64>) -> Option<u64> {
    let (gold, count) = (gold?, count?);
    (count > 0 && gold > 0 && gold % count == 0).then(|| gold / count)
}

/// OCR nie widzi samotnej cyfry, więc ilość „I want” poniżej 10 wynika z „I have” i kursu.
fn small_count(have: u64, ratio: Fraction) -> Option<u64> {
    let exact = ratio * i128::from(have);
    let count = exact.round();
    let valid = (1..=9).contains(&count.to_integer()) && within_percent(exact, count, 2);
    valid.then(|| count.to_integer().try_into().ok()).flatten()
}

/// Najczęstsza wartość, o ile powtórzyła się co najmniej dwa razy. Przy remisie nie zgaduje.
pub fn majority<T: PartialEq>(votes: Vec<T>) -> Option<T> {
    let count = |value: &T| votes.iter().filter(|v| *v == value).count();
    let top = votes.iter().map(count).max().filter(|top| *top >= 2)?;
    let winner = votes.iter().position(|v| count(v) == top)?;
    let tie = votes.iter().any(|v| count(v) == top && *v != votes[winner]);
    (!tie).then(|| votes.into_iter().nth(winner)).flatten()
}

pub fn parse_count(text: &str) -> Option<u64> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let valid = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
    valid.then(|| digits.parse().ok()).flatten()
}

/// Liczba powtórzona trzy razy. Niezgodne powtórzenie oznacza pomyłkę OCR.
/// W polu są same cyfry, więc „I” oraz „l” to jedynki.
pub fn parse_tripled(text: &str) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if matches!(c, 'I' | 'l') { '1' } else { c })
        .collect();
    let number = text.get(..text.len() / 3)?;
    (!number.is_empty() && text == number.repeat(3)).then(|| number.to_owned())
}

/// Jedna strona kursu. Trzy cyfry po kropce mogłyby oznaczać tysiące, więc nie zgaduje.
pub fn parse_ratio_part(text: &str) -> Option<Fraction> {
    let ambiguous = text.split_once('.').is_some_and(|(_, d)| d.len() > 2);
    let valid = !ambiguous && text.chars().all(|c| c.is_ascii_digit() || c == '.');
    valid.then(|| parse_positive(text).ok()).flatten()
}

/// Gold w ekwipunku, np. `46.627`. Pełne grupy po trzy cyfry wykrywają zgubioną cyfrę.
pub fn parse_player_gold(text: &str) -> Option<u64> {
    let groups: Vec<&str> = text.trim().split(['.', ',', ' ', '\u{a0}']).collect();
    let valid = groups.iter().enumerate().all(|(i, group)| {
        group.bytes().all(|b| b.is_ascii_digit())
            && (group.len() == 3 || i == 0 && (1..=2).contains(&group.len()))
    });
    valid.then(|| groups.concat().parse().ok()).flatten()
}

/// Gra pisze kursy z kropką, np. `16.03 : 1`. Przecinek byłby niejednoznaczny, więc odpada.
pub fn parse_ratio(text: &str) -> Option<Fraction> {
    (text.matches(':').count() == 1 && !text.contains([',', '/']))
        .then(|| parse_positive(text).ok())
        .flatten()
}

pub fn is_no_stock(text: &str) -> bool {
    similarity(&simplify(text), &simplify("No Stock")) >= MIN_SIMILARITY
}

/// Kurs „a : b” z powtórzonych cyfr „abab”. Niezgodne powtórzenie oznacza pomyłkę OCR.
pub fn parse_repeated_digits(text: &str) -> Option<Fraction> {
    match text.trim().as_bytes() {
        [a @ b'1'..=b'9', b @ b'1'..=b'9', c, d] if (a, b) == (c, d) => {
            Some(Fraction::new((a - b'0').into(), (b - b'0').into()))
        }
        _ => None,
    }
}

fn within_percent(a: Fraction, b: Fraction, percent: i128) -> bool {
    let difference = if a > b { a - b } else { b - a };
    difference * 100 <= b * percent
}

fn best_name<'a>(texts: &[String], names: &[&'a str]) -> Option<&'a str> {
    let texts: Vec<Vec<char>> = texts
        .iter()
        .map(|t| simplify(t))
        .filter(|t| !t.is_empty())
        .collect();
    let mut best: Option<(&str, f32)> = None;
    let mut tie = false;
    for name in names {
        let simple = simplify(name);
        let score = texts
            .iter()
            .map(|t| similarity(t, &simple))
            .fold(0.0, f32::max);
        match best {
            Some((_, top)) if score < top => {}
            Some((_, top)) if score == top => tie = true,
            _ => {
                best = Some((name, score));
                tie = false;
            }
        }
    }
    best.filter(|(_, score)| *score >= MIN_SIMILARITY && !tie)
        .map(|(name, _)| name)
}

fn simplify(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Cyfry muszą się zgadzać dokładnie: „Level 18” i „Level 19” to różne przedmioty.
fn similarity(a: &[char], b: &[char]) -> f32 {
    let digits = |t: &[char]| {
        t.iter()
            .copied()
            .filter(char::is_ascii_digit)
            .collect::<Vec<_>>()
    };
    if digits(a) != digits(b) {
        return 0.0;
    }
    let longest = a.len().max(b.len()).max(1);
    1.0 - distance(a, b) as f32 / longest as f32
}

fn distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let substitution = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = substitution.min(diagonal + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: [&str; 7] = [
        EXALTED,
        CHAOS,
        DIVINE,
        "Regal Orb",
        "Uncut Skill Gem (Level 18)",
        "Uncut Skill Gem (Level 19)",
        "Medved's Saga",
    ];

    fn raw(want: &str, have: &str, ratio: &str) -> RawReading {
        RawReading {
            want_names: vec![want.into()],
            have_names: vec![have.into()],
            order_ratio: parse_ratio(ratio),
            ..RawReading::default()
        }
    }

    #[test]
    fn matches_names_despite_ocr_noise() {
        let find = |text: &str| best_name(&[text.to_owned()], &NAMES);
        assert_eq!(find("Medveds Sago"), Some("Medved's Saga"));
        assert_eq!(
            find("Uncut Skill Gem (Level 19)"),
            Some("Uncut Skill Gem (Level 19)")
        );
        assert_eq!(find("Uncut Skill Gem (Level 17)"), None);
        assert_eq!(find("Uncut Skill Gem"), None);
        assert_eq!(find("PLACE ORDER"), None);
        assert_eq!(find(""), None);
    }

    #[test]
    fn majority_needs_a_clear_winner() {
        assert_eq!(majority(vec![1, 7, 1]), Some(1));
        assert_eq!(majority(vec![7]), None);
        assert_eq!(majority(vec![1, 1, 7, 7]), None);
        assert_eq!(majority(Vec::<u8>::new()), None);
    }

    #[test]
    fn rejects_ambiguous_numbers() {
        assert_eq!(parse_count("44 640"), Some(44_640));
        assert_eq!(parse_count("4-4 640"), None);
        assert_eq!(parse_ratio("16.03 : 1"), Some(Fraction::new(1603, 100)));
        assert_eq!(parse_ratio("1,014 : 1"), None);
        assert_eq!(parse_ratio("372"), None);
    }

    #[test]
    fn player_gold_needs_complete_groups() {
        for (text, gold) in [
            ("46.627", 46_627),
            ("1,234 567", 1_234_567),
            ("0", 0),
            ("850", 850),
        ] {
            assert_eq!(parse_player_gold(text), Some(gold), "{text}");
        }
        for text in ["", "46.62", "46.6271", "46627", ".627", "46.627 x"] {
            assert_eq!(parse_player_gold(text), None, "{text}");
        }
    }

    #[test]
    fn repeated_digits_must_agree() {
        assert_eq!(parse_repeated_digits("1717"), Some(Fraction::new(1, 7)));
        for text in ["", "17", "1711", "0101", "1010", "171717", "l7l7"] {
            assert_eq!(parse_repeated_digits(text), None, "{text}");
        }
    }

    #[test]
    fn buying_item_inverts_ratio_and_computes_fee() {
        let mut raw = raw("Regal Orb", EXALTED, "1 : 30");
        raw.want_count = Some(100);
        raw.gold = Some(20_000);
        let update = raw.interpret(&NAMES).unwrap().update().unwrap();
        assert_eq!(update.item.as_deref(), Some("Regal Orb"));
        assert_eq!(update.field, PriceField::ItemCostEx);
        assert_eq!(update.value, Some(Fraction::from_integer(30)));
        assert_eq!(update.item_fee, Some(200));
    }

    #[test]
    fn buys_items_for_divine_and_chaos() {
        for (have, field) in [
            (DIVINE, PriceField::ItemCostDivine),
            (CHAOS, PriceField::ItemCostChaos),
        ] {
            let mut raw = raw("Regal Orb", have, "4 : 1");
            raw.want_count = Some(100);
            raw.gold = Some(20_000);
            let reading = raw.interpret(&NAMES).unwrap();
            assert!(reading.warnings.is_empty());
            let update = reading.update().unwrap();
            assert_eq!(update.item.as_deref(), Some("Regal Orb"));
            assert_eq!(update.field, field);
            assert_eq!(update.value, Some(Fraction::new(1, 4)));
            assert_eq!(update.item_fee, Some(200));
        }
    }

    #[test]
    fn derives_single_digit_count_from_ratio() {
        assert_eq!(small_count(600, Fraction::new(1, 600)), Some(1));
        assert_eq!(small_count(226, Fraction::new(100, 7533)), Some(3));
        assert_eq!(small_count(100, Fraction::new(1, 40)), None);
        assert_eq!(small_count(600, Fraction::new(1, 30)), None);

        let mut raw = raw("Regal Orb", EXALTED, "1 : 600");
        raw.have_count = Some(600);
        raw.gold = Some(1500);
        let reading = raw.interpret(&NAMES).unwrap();
        assert_eq!((reading.fee, reading.warnings.len()), (Some(1500), 0));
    }

    #[test]
    fn missing_fee_matters_only_when_buying() {
        assert_eq!(
            raw("Regal Orb", EXALTED, "1 : 5")
                .interpret(&NAMES)
                .unwrap()
                .warnings
                .len(),
            1
        );
        assert!(
            raw(DIVINE, "Regal Orb", "1 : 5")
                .interpret(&NAMES)
                .unwrap()
                .warnings
                .is_empty()
        );
    }

    #[test]
    fn maps_every_supported_direction() {
        use PriceField::*;
        for (want, have, field) in [
            (DIVINE, "Regal Orb", ItemSellsDivine),
            (CHAOS, "Regal Orb", ItemSellsChaos),
            (EXALTED, "Regal Orb", ItemSellsEx),
            (EXALTED, DIVINE, DivineSellsEx),
            (EXALTED, CHAOS, ChaosSellsEx),
        ] {
            let update = raw(want, have, "2 : 1")
                .interpret(&NAMES)
                .unwrap()
                .update()
                .unwrap();
            assert_eq!(
                (update.field, update.value),
                (field, Some(Fraction::from_integer(2)))
            );
        }
        for (want, have) in [
            (DIVINE, EXALTED),
            ("Regal Orb", "Medved's Saga"),
            (CHAOS, DIVINE),
        ] {
            assert!(
                raw(want, have, "2 : 1")
                    .interpret(&NAMES)
                    .unwrap()
                    .update()
                    .is_err()
            );
        }
    }

    #[test]
    fn no_stock_ignores_order_ratio_and_clears_price() {
        assert!(is_no_stock("No Stock") && is_no_stock("No Stcck"));
        assert!(!is_no_stock("") && !is_no_stock("372 : 1"));
        for (want, have) in [
            (DIVINE, "Regal Orb"),
            ("Regal Orb", EXALTED),
            (EXALTED, DIVINE),
        ] {
            let mut raw = raw(want, have, "1 : 1");
            raw.no_stock = true;
            let reading = raw.interpret(&NAMES).unwrap();
            assert_eq!((reading.ratio, reading.warnings.len()), (None, 1));
            assert_eq!(reading.update().unwrap().value, None);
        }
    }

    #[test]
    fn currency_rates_prefer_market_ratio() {
        let ratio = |want, have, order, market| {
            let mut raw = raw(want, have, order);
            raw.market_ratio = parse_ratio(market);
            let reading = raw.interpret(&NAMES).unwrap();
            let warnings = reading.warnings.len();
            (reading.update().unwrap().value.unwrap(), warnings)
        };
        let whole = Fraction::from_integer;
        for have in [DIVINE, CHAOS] {
            assert_eq!(ratio(EXALTED, have, "105 : 1", "100 : 1"), (whole(100), 0));
            // Nieczytelny kurs zlecenia nie przeszkadza, a brak rynkowego daje ostrzeżenie.
            assert_eq!(ratio(EXALTED, have, "", "100 : 1"), (whole(100), 0));
            assert_eq!(ratio(EXALTED, have, "105 : 1", ""), (whole(105), 1));
        }
        // Ceny przedmiotów nadal biorą kurs zlecenia.
        let item = ratio(EXALTED, "Regal Orb", "105 : 1", "100 : 1");
        assert_eq!(item, (whole(105), 0));
    }

    #[test]
    fn offers_set_the_price_and_follow_its_direction() {
        let trades = |text: &str, complete| {
            Some(Trades {
                levels: Book::parse(text).unwrap().recip().levels().to_vec(),
                complete,
            })
        };
        let read = |trades, market| {
            let mut raw = raw("Regal Orb", EXALTED, "1 : 50");
            (raw.want_count, raw.gold) = (Some(100), Some(20_000));
            (raw.trades, raw.market_ratio) = (trades, parse_ratio(market));
            let reading = raw.interpret(&NAMES).unwrap();
            (reading.update().unwrap(), reading.warnings.len())
        };
        let (update, warnings) = read(trades("1@48; 2@49", true), "1 : 48");
        assert_eq!(update.value, Some(Fraction::from_integer(48)));
        assert_eq!(update.offers, Book::parse("1@48; 2@49"));
        assert_eq!(warnings, 0);

        assert_eq!(read(trades("1@48", false), "1 : 48").1, 1);
        // Lista niezgodna z Market Ratio to błąd OCR: zostaje kurs zlecenia bez zapasu.
        let (update, warnings) = read(trades("1@43; 2@49", true), "1 : 48");
        assert_eq!(update.value, Some(Fraction::from_integer(50)));
        assert_eq!((update.offers, warnings), (None, 1));
    }

    #[test]
    fn tripled_number_must_repeat() {
        for (text, number) in [
            ("444", "4"),
            ("Ill", "1"),
            ("34 34 34", "34"),
            ("1.7151.715 1.715", "1.715"),
        ] {
            assert_eq!(parse_tripled(text).as_deref(), Some(number), "{text}");
        }
        for text in ["", "4", "44", "4414", "34 34", "34 34 84"] {
            assert_eq!(parse_tripled(text), None, "{text}");
        }
        assert_eq!(parse_ratio_part("51.75"), Some(Fraction::new(207, 4)));
        for text in ["1.500", "1:2", "0", "x"] {
            assert_eq!(parse_ratio_part(text), None, "{text}");
        }
    }

    #[test]
    fn warns_about_suspicious_reading() {
        let mut raw = raw(EXALTED, DIVINE, "372 : 1");
        raw.market_ratio = parse_ratio("300 : 1");
        let reading = raw.interpret(&NAMES).unwrap();
        assert_eq!(reading.warnings.len(), 1);
    }
}
