use image::RgbaImage;
use image::imageops::{FilterType, crop_imm, replace, resize};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::{HSTRING, Result as WinResult};

use crate::book::Level;
use crate::rate::Fraction;
use crate::reading::{
    RawReading, Reading, Trades, is_no_stock, majority, parse_count, parse_player_gold,
    parse_ratio, parse_ratio_part, parse_repeated_digits, parse_tripled,
};

const REFERENCE_HEIGHT: f32 = 1080.0;
const SCALES: [u32; 5] = [2, 3, 4, 5, 6];

/// Położenie pola względem środka napisu „PLACE ORDER” przy wysokości 1080 px.
#[derive(Clone, Copy)]
struct Field {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

const fn field(x: f32, y: f32, width: f32, height: f32) -> Field {
    Field {
        x,
        y,
        width,
        height,
    }
}

// Długie nazwy gra łamie na dwa wiersze, dlatego pola nazw są wyższe.
const WANT_NAME: Field = field(-319.0, -100.0, 175.0, 42.0);
const WANT_COUNT: Field = field(-128.0, -93.0, 74.0, 28.0);
const ORDER_RATIO: Field = field(-47.0, -93.0, 96.0, 26.0);
const HAVE_COUNT: Field = field(55.0, -93.0, 72.0, 28.0);
const HAVE_NAME: Field = field(181.0, -100.0, 160.0, 42.0);
const MARKET_RATIO: Field = field(-97.0, -135.0, 200.0, 22.0);
const GOLD: Field = field(-15.0, -42.0, 110.0, 22.0);

// Lista ofert po najechaniu na Market Ratio. Zasłania ilości, kurs zlecenia i „PLACE ORDER”.
const TRADES_STOCK_HEADER: Field = field(7.0, -105.0, 62.0, 21.0);
const TRADES_RATIO: Field = field(-86.0, -85.0, 86.0, 22.0);
const TRADES_STOCK: Field = field(9.0, -85.0, 58.0, 22.0);
const TRADES_ROW_HEIGHT: f32 = 23.2;
/// Szósty wiersz, „< 1 : 51.75”, zbiera wszystkie gorsze oferty bez podania ceny.
const TRADES_ROWS: usize = 5;
/// Od środka między nagłówkami „Ratio” i „Stock” do środka „PLACE ORDER”.
const FROM_TRADES_HEADER: (f32, f32) = (7.0, 93.0);
/// O tyle najjaśniejszy piksel napisu odstaje od tła; w pustym wierszu różnica nie przekracza 50.
const INK_CONTRAST: u8 = 75;
/// Jaka część zakresu między tłem a napisem to nadal tło.
const BACKGROUND: f32 = 0.3;
/// Za kropką dziesiętną są około 2 px przerwy, a za dwukropkiem około 8 px.
const COLON_GAP: u32 = 4;
/// Cyfry jednej liczby dzielą około 2 px, a obie strony kursu około 16 px.
const NUMBER_GAP: u32 = 7;

/// Gold w panelu ekwipunku. Panel trzyma się prawej krawędzi, więc `x` liczy się od niej.
const PLAYER_GOLD: Field = field(-618.0, 866.0, 74.0, 28.0);

/// Położenie okna giełdy na zrzucie.
#[derive(Debug, Clone, Copy)]
pub struct Panel {
    /// Środek napisu „PLACE ORDER”.
    anchor: (f32, f32),
    /// Lista ofert jest rozwinięta i zasłania część okna.
    pub covered: bool,
}

impl Panel {
    pub fn market_point(self, image: &RgbaImage) -> (i32, i32) {
        self.point(image, 0.0, -124.0)
    }

    /// Miejsce w oknie giełdy, nad którym nic się nie rozwija.
    pub fn empty_point(self, image: &RgbaImage) -> (i32, i32) {
        self.point(image, 0.0, 400.0)
    }

    fn point(self, image: &RgbaImage, x: f32, y: f32) -> (i32, i32) {
        let ui = image.height() as f32 / REFERENCE_HEIGHT;
        let at = |anchor: f32, offset: f32| (anchor + offset * ui).round() as i32;
        (at(self.anchor.0, x), at(self.anchor.1, y))
    }
}

pub struct Reader {
    engine: OcrEngine,
}

impl Reader {
    pub fn new(languages: &[String]) -> Result<Self, String> {
        languages
            .iter()
            .find_map(|tag| {
                let language = Language::CreateLanguage(&HSTRING::from(tag.as_str())).ok()?;
                OcrEngine::TryCreateFromLanguage(&language).ok()
            })
            .or_else(|| OcrEngine::TryCreateFromUserProfileLanguages().ok())
            .map(|engine| Self { engine })
            .ok_or_else(|| "Windows nie ma zainstalowanego żadnego języka OCR.".into())
    }

    pub fn read(&self, image: &RgbaImage, item_names: &[&str]) -> Result<Reading, String> {
        self.read_at(image, None, self.locate(image)?, item_names)
    }

    pub fn locate(&self, image: &RgbaImage) -> Result<Panel, String> {
        self.find_panel(image)
            .map_err(ocr_error)?
            .ok_or_else(|| "Nie widzę okna Currency Exchange na zrzucie.".into())
    }

    /// `trades` to drugi zrzut tego samego okna, z rozwiniętą listą ofert.
    pub fn read_at(
        &self,
        image: &RgbaImage,
        trades: Option<&RgbaImage>,
        panel: Panel,
        item_names: &[&str],
    ) -> Result<Reading, String> {
        // Sam zrzut z listą też wystarczy, tylko bez ilości i opłaty.
        let covered = panel.covered && trades.is_none();
        let trades = if covered { Some(image) } else { trades };
        self.read_fields(image, trades, panel.anchor, covered)
            .map_err(ocr_error)?
            .interpret(item_names)
    }

    pub fn no_stock(&self, image: &RgbaImage, panel: Panel) -> Result<bool, String> {
        self.shows_no_stock(image, panel.anchor).map_err(ocr_error)
    }

    fn shows_no_stock(&self, image: &RgbaImage, anchor: (f32, f32)) -> WinResult<bool> {
        let text = |t: &str| is_no_stock(t).then_some(());
        Ok(self.voted(image, anchor, MARKET_RATIO, text)?.is_some())
    }

    /// Czy na zrzucie jest rozwinięta lista ofert.
    pub fn trades_open(&self, image: &RgbaImage, panel: Panel) -> Result<bool, String> {
        for scale in [2, 3, 4] {
            let text = self.text(image, panel.anchor, TRADES_STOCK_HEADER, scale);
            if text.map_err(ocr_error)?.trim() == "Stock" {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Czyta oferty od góry i kończy na pustym albo nieczytelnym wierszu.
    fn trades(&self, image: &RgbaImage, anchor: (f32, f32)) -> WinResult<Trades> {
        let mut levels: Vec<Level> = Vec::new();
        for row in 0..TRADES_ROWS {
            let at = |field: Field| Field {
                y: field.y + TRADES_ROW_HEIGHT * row as f32,
                ..field
            };
            let (ratio, stock) = (at(TRADES_RATIO), at(TRADES_STOCK));
            let cells = (
                TradeCell::new(image, anchor, ratio),
                TradeCell::new(image, anchor, stock),
            );
            let (rate, stock) = match cells {
                (None, None) => break,
                (Some(ratio), Some(stock)) => {
                    (self.trade_ratio(&ratio)?, self.trade_stock(&stock)?)
                }
                _ => (None, None),
            };
            let level = rate.zip(stock).map(|(rate, stock)| Level {
                rate,
                stock: Some(stock.into()),
            });
            // Oferty są ułożone od najlepszej, więc inna kolejność oznacza pomyłkę OCR.
            match level.filter(|l| levels.last().is_none_or(|last| l.rate < last.rate)) {
                Some(level) => levels.push(level),
                None => {
                    return Ok(Trades {
                        levels,
                        complete: false,
                    });
                }
            }
        }
        Ok(Trades {
            levels,
            complete: true,
        })
    }

    /// Kurs „a : b” z wiersza listy. OCR gubi blady dwukropek, więc każda strona idzie osobno.
    fn trade_ratio(&self, cell: &TradeCell) -> WinResult<Option<Fraction>> {
        let [left, right] = cell.numbers()[..] else {
            return Ok(None);
        };
        let (left, right) = (self.number(cell, left)?, self.number(cell, right)?);
        let part = |text: Option<String>| text.and_then(|t| parse_ratio_part(&t));
        Ok(part(left).zip(part(right)).map(|(a, b)| a / b))
    }

    fn trade_stock(&self, cell: &TradeCell) -> WinResult<Option<u64>> {
        let [stock] = cell.numbers()[..] else {
            return Ok(None);
        };
        let text = self.number(cell, stock)?;
        Ok(text.and_then(|t| parse_player_gold(&t)).filter(|s| *s > 0))
    }

    /// OCR nie widzi krótkich napisów, dlatego dostaje liczbę powtórzoną trzy razy.
    fn number(&self, cell: &TradeCell, (left, right): (u32, u32)) -> WinResult<Option<String>> {
        // Zakres jest w pikselach dla 1080 px, a wycinek powstaje z oryginalnego zrzutu.
        let left = ((left as f32 - 1.0).max(0.0) * cell.ui) as u32;
        let right = ((right + 1) as f32 * cell.ui).ceil() as u32;
        let width = right.min(cell.pixels.width()) - left;
        let digits = crop_imm(&cell.pixels, left, 0, width, cell.pixels.height()).to_image();
        let mut votes = Vec::new();
        for scale in SCALES {
            let digits = rescaled(&digits, scale as f32 / cell.ui);
            let line = in_line(&[&digits; 3], 8 * scale, scale, 0);
            votes.extend(parse_tripled(&self.line(&line)?));
        }
        Ok(majority(votes))
    }

    fn read_fields(
        &self,
        image: &RgbaImage,
        trades: Option<&RgbaImage>,
        anchor: (f32, f32),
        covered: bool,
    ) -> WinResult<RawReading> {
        let count = |f| match covered {
            true => Ok(None),
            false => self.voted(image, anchor, f, parse_count),
        };
        let name = |f| -> WinResult<Vec<String>> {
            SCALES
                .iter()
                .map(|&s| self.text(image, anchor, f, s))
                .collect()
        };
        Ok(RawReading {
            want_names: name(WANT_NAME)?,
            have_names: name(HAVE_NAME)?,
            order_ratio: match covered {
                true => None,
                false => self.ratio(image, anchor, ORDER_RATIO)?,
            },
            // Rynek mógł się zmienić między zrzutami, a kurs ma pasować do listy ofert.
            market_ratio: self.ratio(trades.unwrap_or(image), anchor, MARKET_RATIO)?,
            trades: trades.map(|t| self.trades(t, anchor)).transpose()?,
            no_stock: self.shows_no_stock(image, anchor)?,
            want_count: count(WANT_COUNT)?,
            have_count: count(HAVE_COUNT)?,
            gold: count(GOLD)?,
            player_gold: self.voted(
                image,
                (image.width() as f32, 0.0),
                PLAYER_GOLD,
                parse_player_gold,
            )?,
        })
    }

    /// Pojedynczy odczyt potrafi pomylić „1” z „7”, dlatego każde powiększenie ma głos.
    fn voted<T: PartialEq>(
        &self,
        image: &RgbaImage,
        anchor: (f32, f32),
        field: Field,
        parse: impl Fn(&str) -> Option<T>,
    ) -> WinResult<Option<T>> {
        let mut votes = Vec::new();
        for scale in SCALES {
            votes.extend(parse(&self.text(image, anchor, field, scale)?));
        }
        Ok(majority(votes))
    }

    /// OCR pomija samotne znaki, więc „1 : 7” nie widzi wcale. Wtedy skleja cyfry w „1717”.
    fn ratio(
        &self,
        image: &RgbaImage,
        anchor: (f32, f32),
        field: Field,
    ) -> WinResult<Option<Fraction>> {
        let mut votes = Vec::new();
        for scale in SCALES {
            let Some(crop) = enlarged_field(image, anchor, field, scale) else {
                continue;
            };
            let text = self.line(&crop)?;
            if !text.trim().is_empty() {
                votes.extend(parse_ratio(&text));
            } else if let Some(digits) = repeat_lone_digits(&crop, scale) {
                votes.extend(parse_repeated_digits(&self.line(&digits)?));
            }
        }
        Ok(majority(votes))
    }

    fn text(
        &self,
        image: &RgbaImage,
        anchor: (f32, f32),
        field: Field,
        scale: u32,
    ) -> WinResult<String> {
        enlarged_field(image, anchor, field, scale)
            .map_or_else(|| Ok(String::new()), |crop| self.line(&crop))
    }

    fn line(&self, image: &RgbaImage) -> WinResult<String> {
        Ok(self
            .recognize(image)?
            .into_iter()
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join(" "))
    }

    fn find_panel(&self, image: &RgbaImage) -> WinResult<Option<Panel>> {
        for scale in [1, 2] {
            let limit = OcrEngine::MaxImageDimension()?;
            if image.width().max(image.height()) * scale > limit {
                break;
            }
            let enlarged;
            let source = if scale == 1 {
                image
            } else {
                enlarged = resize(
                    image,
                    image.width() * scale,
                    image.height() * scale,
                    FilterType::CatmullRom,
                );
                &enlarged
            };
            let lines = self.recognize(source)?;
            let order = lines
                .iter()
                .find(|l| l.text.to_uppercase().contains("PLACE ORDER"))
                .map(|l| (l.center, false));
            let ui = source.height() as f32 / REFERENCE_HEIGHT;
            if let Some((center, covered)) =
                order.or_else(|| trades_anchor(&lines, ui).map(|a| (a, true)))
            {
                let scale = scale as f32;
                return Ok(Some(Panel {
                    anchor: (center.0 / scale, center.1 / scale),
                    covered,
                }));
            }
        }
        Ok(None)
    }

    fn recognize(&self, image: &RgbaImage) -> WinResult<Vec<Line>> {
        let mut pixels = image.as_raw().clone();
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        let writer = DataWriter::new()?;
        writer.WriteBytes(&pixels)?;
        let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
            &writer.DetachBuffer()?,
            BitmapPixelFormat::Bgra8,
            image.width() as i32,
            image.height() as i32,
        )?;
        let result = self.engine.RecognizeAsync(&bitmap)?.join()?;

        let mut lines = Vec::new();
        for line in result.Lines()? {
            let (mut left, mut top) = (f32::MAX, f32::MAX);
            let (mut right, mut bottom) = (0.0_f32, 0.0_f32);
            for word in line.Words()? {
                let r = word.BoundingRect()?;
                left = left.min(r.X);
                top = top.min(r.Y);
                right = right.max(r.X + r.Width);
                bottom = bottom.max(r.Y + r.Height);
            }
            lines.push(Line {
                text: line.Text()?.to_string_lossy(),
                center: ((left + right) / 2.0, (top + bottom) / 2.0),
            });
        }
        Ok(lines)
    }
}

struct Line {
    text: String,
    center: (f32, f32),
}

fn ocr_error(error: windows::core::Error) -> String {
    format!("Błąd OCR: {error}")
}

/// Położenie zasłoniętego „PLACE ORDER” na podstawie nagłówków „Ratio” i „Stock” listy ofert.
fn trades_anchor(lines: &[Line], ui: f32) -> Option<(f32, f32)> {
    let named = |name| lines.iter().filter(move |l| l.text.trim() == name);
    named("Ratio").find_map(|ratio| {
        let stock = named("Stock").find(|stock| {
            let (dx, dy) = (
                stock.center.0 - ratio.center.0,
                stock.center.1 - ratio.center.1,
            );
            (dx - 88.0 * ui).abs() < 8.0 * ui && dy.abs() < 4.0 * ui
        })?;
        Some((
            (ratio.center.0 + stock.center.0) / 2.0 + FROM_TRADES_HEADER.0 * ui,
            (ratio.center.1 + stock.center.1) / 2.0 + FROM_TRADES_HEADER.1 * ui,
        ))
    })
}

/// Komórka listy ofert z usuniętym tłem.
struct TradeCell {
    pixels: RgbaImage,
    /// Ile razy zrzut jest większy niż przy wysokości 1080 px.
    ui: f32,
}

impl TradeCell {
    /// `None` oznacza pustą komórkę.
    fn new(image: &RgbaImage, anchor: (f32, f32), field: Field) -> Option<Self> {
        let mut pixels = crop_field(image, anchor, field);
        let mut values: Vec<u8> = pixels.pixels().map(brightness).collect();
        values.sort_unstable();
        let (middle, brightest) = (*values.get(values.len() / 2)?, *values.last()?);
        if brightest - middle < INK_CONTRAST {
            return None;
        }
        let range = f32::from(brightest - middle);
        let darkest = f32::from(middle) + BACKGROUND * range;
        for pixel in pixels.pixels_mut() {
            let value = (f32::from(brightness(pixel)) - darkest) / (range * (1.0 - BACKGROUND));
            let value = (value.clamp(0.0, 1.0) * 255.0) as u8;
            *pixel = image::Rgba([value, value, value, 255]);
        }
        let ui = image.height() as f32 / REFERENCE_HEIGHT;
        Some(Self { pixels, ui })
    }

    /// Zakresy kolumn kolejnych liczb, bez dwukropka między nimi, w pikselach dla 1080 px.
    fn numbers(&self) -> Vec<(u32, u32)> {
        number_columns(&glyphs(&rescaled(&self.pixels, 1.0 / self.ui)))
    }
}

fn rescaled(image: &RgbaImage, factor: f32) -> RgbaImage {
    let target = |size: u32| (size as f32 * factor).round().max(1.0) as u32;
    resize(
        image,
        target(image.width()),
        target(image.height()),
        FilterType::CatmullRom,
    )
}

fn number_columns(glyphs: &[Glyph]) -> Vec<(u32, u32)> {
    let tallest = glyphs.iter().map(|g| g.height).max().unwrap_or(0);
    let mut numbers: Vec<(u32, u32)> = Vec::new();
    for (index, glyph) in glyphs.iter().enumerate() {
        // Kropka dziesiętna stoi tuż przed następną cyfrą, a dwukropek i pyłki tła dalej.
        let next = glyphs.get(index + 1).map_or(u32::MAX, |g| g.left);
        if glyph.height * 5 < tallest * 3 && next - glyph.right >= COLON_GAP {
            continue;
        }
        match numbers.last_mut() {
            Some(last) if glyph.left - last.1 < NUMBER_GAP => last.1 = glyph.right,
            _ => numbers.push((glyph.left, glyph.right)),
        }
    }
    numbers
}

fn crop_field(image: &RgbaImage, anchor: (f32, f32), field: Field) -> RgbaImage {
    let ui = image.height() as f32 / REFERENCE_HEIGHT;
    let x = (anchor.0 + field.x * ui).max(0.0) as u32;
    let y = (anchor.1 + field.y * ui).max(0.0) as u32;
    let (width, height) = ((field.width * ui) as u32, (field.height * ui) as u32);
    crop_imm(image, x, y, width, height).to_image()
}

/// Wycinek pola o wyraźnym kontraście, `scale` razy większy niż przy wysokości 1080 px.
fn enlarged_field(
    image: &RgbaImage,
    anchor: (f32, f32),
    field: Field,
    scale: u32,
) -> Option<RgbaImage> {
    let ui = image.height() as f32 / REFERENCE_HEIGHT;
    let mut crop = crop_field(image, anchor, field);
    if crop.width() == 0 || crop.height() == 0 {
        return None;
    }
    stretch_contrast(&mut crop);
    let target = |size: u32| ((size * scale) as f32 / ui).round().max(1.0) as u32;
    Some(resize(
        &crop,
        target(crop.width()),
        target(crop.height()),
        FilterType::CatmullRom,
    ))
}

/// Z pola „a : b” o pojedynczych znakach robi zwarty napis „abab”.
fn repeat_lone_digits(crop: &RgbaImage, scale: u32) -> Option<RgbaImage> {
    let glyphs = whole_glyphs(crop, scale);
    let [left, colon, right] = glyphs.as_slice() else {
        return None;
    };
    if colon.height >= left.height.min(right.height) {
        return None;
    }
    Some(repeated(crop, scale, &[left, right, left, right]))
}

/// Bez ramki pola i dolnych krawędzi napisu nad nim.
fn whole_glyphs(crop: &RgbaImage, scale: u32) -> Vec<Glyph> {
    glyphs(crop)
        .into_iter()
        .filter(|g| g.left > 0 && g.right < crop.width() && g.height >= 5 * scale)
        .collect()
}

fn repeated(crop: &RgbaImage, scale: u32, glyphs: &[&Glyph]) -> RgbaImage {
    let digits: Vec<RgbaImage> = glyphs
        .iter()
        .map(|g| crop_imm(crop, g.left - 1, 0, g.right - g.left + 2, crop.height()).to_image())
        .collect();
    in_line(&digits.iter().collect::<Vec<_>>(), scale, scale, 20)
}

/// Ustawia wycinki obok siebie, z marginesem potrzebnym OCR.
fn in_line(parts: &[&RgbaImage], gap: u32, scale: u32, background: u8) -> RgbaImage {
    let step = |part: &RgbaImage| part.width() + gap;
    let margin = 20 * scale;
    let height = parts.iter().map(|p| p.height()).max().unwrap_or(0);
    let mut line = RgbaImage::from_pixel(
        2 * margin + parts.iter().map(|p| step(p)).sum::<u32>(),
        height + 8 * scale,
        image::Rgba([background, background, background, 255]),
    );
    let mut x = margin;
    for part in parts {
        replace(&mut line, *part, x.into(), (4 * scale).into());
        x += step(part);
    }
    line
}

struct Glyph {
    left: u32,
    right: u32,
    height: u32,
}

/// Znaki rozdzielone kolumnami bez jasnych pikseli.
fn glyphs(crop: &RgbaImage) -> Vec<Glyph> {
    let mut found = Vec::new();
    let mut current: Option<(u32, u32, u32)> = None;
    for x in 0..=crop.width() {
        let mut ink =
            (0..crop.height()).filter(|&y| x < crop.width() && crop.get_pixel(x, y).0[0] >= 128);
        if let Some(top) = ink.next() {
            let bottom = ink.next_back().unwrap_or(top);
            let (left, old_top, old_bottom) = current.unwrap_or((x, top, bottom));
            current = Some((left, old_top.min(top), old_bottom.max(bottom)));
        } else if let Some((left, top, bottom)) = current.take() {
            found.push(Glyph {
                left,
                right: x,
                height: bottom - top + 1,
            });
        }
    }
    found
}

fn brightness(pixel: &image::Rgba<u8>) -> u8 {
    pixel.0[0].max(pixel.0[1]).max(pixel.0[2])
}

/// Ilości w polach są szare lub czerwone na ciemnym tle i bez tego OCR je pomija.
fn stretch_contrast(image: &mut RgbaImage) {
    let darkest = image.pixels().map(brightness).min().unwrap_or(0);
    let brightest = image.pixels().map(brightness).max().unwrap_or(0);
    let range = u32::from(brightest - darkest).max(1);
    for pixel in image.pixels_mut() {
        let value = (u32::from(brightness(pixel) - darkest) * 255 / range) as u8;
        *pixel = image::Rgba([value, value, value, 255]);
    }
}
