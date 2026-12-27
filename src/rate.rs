use num_rational::Ratio;

pub type Fraction = Ratio<i128>;

const MAX_DIGITS: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseRateError {
    Empty,
    Invalid,
    NotPositive,
    TooLong,
}

impl std::fmt::Display for ParseRateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Empty => "pole jest puste",
            Self::Invalid => "nieprawidłowy zapis, użyj np. 0,11, 11/100 albo 11:100",
            Self::NotPositive => "wartość musi być większa od zera",
            Self::TooLong => "za dużo cyfr",
        })
    }
}

impl std::error::Error for ParseRateError {}

/// Przyjmuje `0,11`, `0.11`, `11/100` oraz `11:100` (jak w grze: „chcę : mam”).
pub fn parse_positive(text: &str) -> Result<Fraction, ParseRateError> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if text.is_empty() {
        return Err(ParseRateError::Empty);
    }
    let value = match text.split_once([':', '/']) {
        Some((left, right)) => {
            let right = parse_decimal(right)?;
            if *right.numer() == 0 {
                return Err(ParseRateError::NotPositive);
            }
            parse_decimal(left)? / right
        }
        None => parse_decimal(&text)?,
    };
    if *value.numer() == 0 {
        return Err(ParseRateError::NotPositive);
    }
    Ok(value)
}

fn parse_decimal(text: &str) -> Result<Fraction, ParseRateError> {
    let (whole, frac) = text.split_once([',', '.']).unwrap_or((text, ""));
    let digits = format!("{whole}{frac}");
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ParseRateError::Invalid);
    }
    if digits.len() > MAX_DIGITS {
        return Err(ParseRateError::TooLong);
    }
    let numer = digits.parse().map_err(|_| ParseRateError::Invalid)?;
    Ok(Fraction::new(numer, 10_i128.pow(frac.len() as u32)))
}

/// Zaokrągla połówki od zera; przecinek dziesiętny jak w polskim zapisie.
pub fn format_fraction(value: Fraction, decimals: u32) -> String {
    let scale = 10_i128.pow(decimals);
    let scaled = (value * scale).round().to_integer();
    let sign = if scaled < 0 { "-" } else { "" };
    let abs = scaled.abs();
    if decimals == 0 {
        return format!("{sign}{abs}");
    }
    format!(
        "{sign}{},{:0width$}",
        abs / scale,
        abs % scale,
        width = decimals as usize
    )
}

/// Zapis bez utraty dokładności: dziesiętny, a gdy się nie da, ułamek `a/b`.
pub fn exact_text(value: Fraction) -> String {
    for decimals in 0..=6 {
        if (value * 10_i128.pow(decimals)).is_integer() {
            return format_fraction(value, decimals);
        }
    }
    format!("{}/{}", value.numer(), value.denom())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_all_notations() {
        let expected = Fraction::new(11, 100);
        for text in ["0,11", "0.11", "11/100", "11:100", " 11 : 100 ", ",11"] {
            assert_eq!(parse_positive(text), Ok(expected), "{text}");
        }
        assert_eq!(parse_positive("16.03 : 1"), Ok(Fraction::new(1603, 100)));
        assert_eq!(parse_positive("1/3"), Ok(Fraction::new(1, 3)));
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(parse_positive("  "), Err(ParseRateError::Empty));
        for text in ["abc", "-1", "1:2:3", "1,2,3", ":", "1:", "."] {
            assert_eq!(parse_positive(text), Err(ParseRateError::Invalid), "{text}");
        }
        for text in ["0", "0,00", "1:0", "0:1"] {
            assert_eq!(
                parse_positive(text),
                Err(ParseRateError::NotPositive),
                "{text}"
            );
        }
        assert_eq!(
            parse_positive("1234567890123456"),
            Err(ParseRateError::TooLong)
        );
    }

    #[test]
    fn exact_text_round_trips() {
        for (value, text) in [
            ((11, 100), "0,11"),
            ((30, 1), "30"),
            ((100, 1603), "100/1603"),
        ] {
            let value = Fraction::new(value.0, value.1);
            assert_eq!(exact_text(value), text);
            assert_eq!(parse_positive(text), Ok(value));
        }
    }

    #[test]
    fn formats_with_rounding() {
        assert_eq!(format_fraction(Fraction::new(1, 3), 2), "0,33");
        assert_eq!(format_fraction(Fraction::new(-1, 2), 2), "-0,50");
        assert_eq!(format_fraction(Fraction::new(1999, 1000), 2), "2,00");
        assert_eq!(format_fraction(Fraction::new(-1, 1000), 2), "0,00");
    }
}
