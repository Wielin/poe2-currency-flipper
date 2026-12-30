use crate::rate::{Fraction, exact_text, parse_positive};

/// Jeden poziom z listy ofert. `stock` to liczba sztuk do odebrania; `None` oznacza brak limitu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub rate: Fraction,
    pub stock: Option<i128>,
}

/// Część wymiany wykonana po jednym kursie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub rate: Fraction,
    pub pay: i128,
    pub receive: i128,
}

/// Oferty od najlepszej do najgorszej; zawsze jest co najmniej jedna.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book(Vec<Level>);

impl From<Fraction> for Book {
    /// Kurs bez listy ofert: zakłada nieograniczony zapas.
    fn from(rate: Fraction) -> Self {
        Self(vec![Level { rate, stock: None }])
    }
}

impl Book {
    pub fn new(levels: Vec<Level>) -> Option<Self> {
        (!levels.is_empty()).then_some(Self(levels))
    }

    pub fn levels(&self) -> &[Level] {
        &self.0
    }

    pub fn best(&self) -> Fraction {
        self.0[0].rate
    }

    /// Zamienia „ile płacisz za sztukę” na „ile dostajesz za jednostkę waluty” i odwrotnie.
    pub fn recip(&self) -> Self {
        let flip = |l: &Level| Level {
            rate: l.rate.recip(),
            ..*l
        };
        Self(self.0.iter().map(flip).collect())
    }

    /// Ile sztuk jest w sumie do odebrania; `None` oznacza brak limitu.
    pub fn total(&self) -> Option<i128> {
        self.0.iter().map(|l| l.stock).sum()
    }

    /// Ile najwyżej dostaniesz za `pay`. Kursy oznaczają „ile dostajesz za jednostkę”.
    pub fn receive(&self, mut pay: i128) -> i128 {
        let mut received = 0;
        for level in &self.0 {
            let affordable = (level.rate * pay).floor().to_integer();
            match level.stock {
                Some(stock) if stock <= affordable => {
                    received += stock;
                    pay -= price(stock, level.rate);
                }
                _ => return received + affordable,
            }
        }
        received
    }

    /// Jak kupić `wanted` sztuk, zaczynając od najlepszych ofert.
    pub fn fills(&self, mut wanted: i128) -> Vec<Fill> {
        let mut fills = Vec::new();
        for level in &self.0 {
            let receive = level.stock.map_or(wanted, |stock| stock.min(wanted));
            if receive > 0 {
                fills.push(Fill {
                    rate: level.rate,
                    pay: price(receive, level.rate),
                    receive,
                });
            }
            wanted -= receive;
        }
        fills
    }

    /// Zapis do bazy, np. `1@48; 2@49`.
    pub fn to_text(&self) -> String {
        let level = |l: &Level| match l.stock {
            Some(stock) => format!("{stock}@{}", exact_text(l.rate)),
            None => format!("@{}", exact_text(l.rate)),
        };
        self.0.iter().map(level).collect::<Vec<_>>().join("; ")
    }

    pub fn parse(text: &str) -> Option<Self> {
        let level = |part: &str| {
            let (stock, rate) = part.trim().split_once('@')?;
            let stock = match stock {
                "" => None,
                digits => Some(digits.parse::<i128>().ok().filter(|s| *s > 0)?),
            };
            let rate = parse_positive(rate).ok()?;
            Some(Level { rate, stock })
        };
        Self::new(text.split(';').map(level).collect::<Option<_>>()?)
    }
}

fn price(receive: i128, rate: Fraction) -> i128 {
    (Fraction::from_integer(receive) / rate).ceil().to_integer()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Oferty Liquid Despair za Ex ze zrzutu z gry.
    fn despair() -> Book {
        Book::parse("1@48; 2@49; 34@50; 14@51; 4@51,75").unwrap()
    }

    #[test]
    fn walks_through_levels() {
        let book = despair().recip();
        assert_eq!(book.total(), Some(55));
        for (pay, received) in [(47, 0), (48, 1), (96, 1), (97, 2), (146, 3), (196, 4)] {
            assert_eq!(book.receive(pay), received, "{pay}");
        }
        assert_eq!(book.receive(1_000_000), 55);
        let parts: Vec<_> = book.fills(5).iter().map(|f| (f.receive, f.pay)).collect();
        assert_eq!(parts, [(1, 48), (2, 98), (2, 100)]);
    }

    #[test]
    fn cost_never_exceeds_payment() {
        for book in [despair().recip(), Book::parse("3@0,11; 7@0,107").unwrap()] {
            for pay in 0..3000 {
                let cost: i128 = book.fills(book.receive(pay)).iter().map(|f| f.pay).sum();
                assert!(cost <= pay);
            }
        }
    }

    #[test]
    fn text_round_trips() {
        for book in [despair(), Book::from(Fraction::new(100, 1603))] {
            assert_eq!(Book::parse(&book.to_text()), Some(book));
        }
        for text in ["", "48", "0@48", "x@48", "1@48;", "1@0"] {
            assert_eq!(Book::parse(text), None, "{text}");
        }
    }
}
