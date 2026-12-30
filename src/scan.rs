use std::thread::sleep;
use std::time::{Duration, Instant};

use image::RgbaImage;

use crate::capture::{self, Shot};
use crate::ocr::{Panel, Reader};
use crate::reading::Reading;

const POPUP_TIMEOUT: Duration = Duration::from_millis(1000);
const POLL: Duration = Duration::from_millis(40);
/// Lista pojawia się płynnie, więc zrzut do odczytu powstaje chwilę po jej wykryciu.
const FADE: Duration = Duration::from_millis(120);

/// Odczytuje giełdę ze zrzutu `first` i z listy ofert, która wymaga najechania na Market Ratio.
/// Lista zasłania ilości i opłatę, dlatego potrzebne są dwa zrzuty. Kursor wraca na miejsce.
pub fn read(
    reader: &Reader,
    first: &Shot,
    title: &str,
    names: &[&str],
    open_trades: bool,
) -> Result<Reading, String> {
    let panel = reader.locate(&first.image)?;
    if !open_trades || !panel.covered && reader.no_stock(&first.image, panel)? {
        return reader.read_at(&first.image, None, panel, names);
    }
    let second = after_moving_cursor(reader, first, panel, title);
    let mut reading = match (&second, panel.covered) {
        (Some(plain), true) => reader.read_at(plain, Some(&first.image), panel, names)?,
        (Some(trades), false) => reader.read_at(&first.image, Some(trades), panel, names)?,
        (None, _) => reader.read_at(&first.image, None, panel, names)?,
    };
    if second.is_none() && !panel.covered {
        reading.warnings.push(
            "Lista ofert się nie pokazała, więc nie znam zapasu. Nie ruszaj myszą podczas odczytu."
                .into(),
        );
    }
    Ok(reading)
}

/// Najeżdża na Market Ratio albo zjeżdża z niego, gdy lista już zasłania okno.
fn after_moving_cursor(
    reader: &Reader,
    first: &Shot,
    panel: Panel,
    title: &str,
) -> Option<RgbaImage> {
    let point = if panel.covered {
        panel.empty_point(&first.image)
    } else {
        panel.market_point(&first.image)
    };
    let _cursor = MovedCursor::to((first.origin.0 + point.0, first.origin.1 + point.1))?;
    let start = Instant::now();
    while start.elapsed() < POPUP_TIMEOUT {
        sleep(POLL);
        let shot = capture::foreground_window(title).ok()?;
        if reader.trades_open(&shot.image, panel).ok()? != panel.covered {
            sleep(FADE);
            let settled = capture::foreground_window(title).ok()?;
            let open = reader.trades_open(&settled.image, panel).ok()?;
            return (open != panel.covered).then_some(settled.image);
        }
    }
    None
}

/// Przy zwolnieniu odstawia kursor, chyba że gracz sam zdążył nim ruszyć.
struct MovedCursor {
    before: (i32, i32),
    target: (i32, i32),
}

impl MovedCursor {
    fn to(target: (i32, i32)) -> Option<Self> {
        let before = capture::cursor()?;
        capture::move_cursor(target).then_some(Self { before, target })
    }
}

impl Drop for MovedCursor {
    fn drop(&mut self) {
        let untouched = capture::cursor()
            .is_some_and(|(x, y)| (x - self.target.0).abs() <= 2 && (y - self.target.1).abs() <= 2);
        if untouched {
            capture::move_cursor(self.before);
        }
    }
}
