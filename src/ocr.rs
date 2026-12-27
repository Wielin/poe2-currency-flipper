use image::RgbaImage;
use image::imageops::{FilterType, crop_imm, replace, resize};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;
use windows::core::{HSTRING, Result as WinResult};

use crate::rate::Fraction;
use crate::reading::{
    RawReading, Reading, is_no_stock, majority, parse_count, parse_player_gold, parse_ratio,
    parse_repeated_digits,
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

/// Gold w panelu ekwipunku. Panel trzyma się prawej krawędzi, więc `x` liczy się od niej.
const PLAYER_GOLD: Field = field(-618.0, 866.0, 74.0, 28.0);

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
        let anchor = self
            .find_place_order(image)
            .map_err(|e| format!("Błąd OCR: {e}"))?
            .ok_or("Nie widzę okna Currency Exchange na zrzucie.")?;
        let raw = self
            .read_fields(image, anchor)
            .map_err(|e| format!("Błąd OCR: {e}"))?;
        raw.interpret(item_names)
    }

    fn read_fields(&self, image: &RgbaImage, anchor: (f32, f32)) -> WinResult<RawReading> {
        let count = |f| self.voted(image, anchor, f, parse_count);
        let name = |f| -> WinResult<Vec<String>> {
            SCALES
                .iter()
                .map(|&s| self.text(image, anchor, f, s))
                .collect()
        };
        Ok(RawReading {
            want_names: name(WANT_NAME)?,
            have_names: name(HAVE_NAME)?,
            order_ratio: self.ratio(image, anchor, ORDER_RATIO)?,
            market_ratio: self.ratio(image, anchor, MARKET_RATIO)?,
            no_stock: self
                .voted(image, anchor, MARKET_RATIO, |t| {
                    is_no_stock(t).then_some(())
                })?
                .is_some(),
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

    fn find_place_order(&self, image: &RgbaImage) -> WinResult<Option<(f32, f32)>> {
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
            let found = self
                .recognize(source)?
                .into_iter()
                .find(|l| l.text.to_uppercase().contains("PLACE ORDER"));
            if let Some(line) = found {
                let scale = scale as f32;
                return Ok(Some((line.center.0 / scale, line.center.1 / scale)));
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

/// Wycinek pola o wyraźnym kontraście, `scale` razy większy niż przy wysokości 1080 px.
fn enlarged_field(
    image: &RgbaImage,
    anchor: (f32, f32),
    field: Field,
    scale: u32,
) -> Option<RgbaImage> {
    let ui = image.height() as f32 / REFERENCE_HEIGHT;
    let x = (anchor.0 + field.x * ui).max(0.0) as u32;
    let y = (anchor.1 + field.y * ui).max(0.0) as u32;
    let (width, height) = ((field.width * ui) as u32, (field.height * ui) as u32);
    let mut crop = crop_imm(image, x, y, width, height).to_image();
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
    let glyphs: Vec<Glyph> = glyphs(crop)
        .into_iter()
        // Odpada ramka pola i dolne krawędzie napisu nad kursem.
        .filter(|g| g.left > 0 && g.right < crop.width() && g.height >= 5 * scale)
        .collect();
    let [left, colon, right] = glyphs.as_slice() else {
        return None;
    };
    if colon.height >= left.height.min(right.height) {
        return None;
    }
    let digits = [left, right]
        .map(|g| crop_imm(crop, g.left - 1, 0, g.right - g.left + 2, crop.height()).to_image());
    let step = |digit: &RgbaImage| digit.width() + scale;
    let margin = 20 * scale;
    let mut line = RgbaImage::from_pixel(
        2 * (margin + step(&digits[0]) + step(&digits[1])),
        crop.height() + 8 * scale,
        image::Rgba([20, 20, 20, 255]),
    );
    let mut x = margin;
    for digit in digits.iter().chain(&digits) {
        replace(&mut line, digit, x.into(), (4 * scale).into());
        x += step(digit);
    }
    Some(line)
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

/// Ilości w polach są szare lub czerwone na ciemnym tle i bez tego OCR je pomija.
fn stretch_contrast(image: &mut RgbaImage) {
    let brightness = |p: &image::Rgba<u8>| p.0[0].max(p.0[1]).max(p.0[2]);
    let darkest = image.pixels().map(brightness).min().unwrap_or(0);
    let brightest = image.pixels().map(brightness).max().unwrap_or(0);
    let range = u32::from(brightest - darkest).max(1);
    for pixel in image.pixels_mut() {
        let value = (u32::from(brightness(pixel) - darkest) * 255 / range) as u8;
        *pixel = image::Rgba([value, value, value, 255]);
    }
}
