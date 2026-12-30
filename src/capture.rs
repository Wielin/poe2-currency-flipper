use image::RgbaImage;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
    SRCCOPY, SelectObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetCursorPos, GetForegroundWindow, GetWindowTextW, SetCursorPos,
};

/// Zrzut okna gry i położenie jego lewego górnego rogu na ekranie.
pub struct Shot {
    pub image: RgbaImage,
    pub origin: (i32, i32),
}

pub fn cursor() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point.x, point.y))
}

/// Tylko przesuwa kursor, nigdy nie klika.
pub fn move_cursor((x, y): (i32, i32)) -> bool {
    unsafe { SetCursorPos(x, y) }.is_ok()
}

/// Robi jeden zrzut okna gry. Odmawia, gdy na wierzchu jest inne okno.
pub fn foreground_window(expected_title: &str) -> Result<Shot, String> {
    let window = unsafe { GetForegroundWindow() };
    let title = title(window);
    if title.trim() != expected_title {
        return Err(format!(
            "Na wierzchu jest „{title}”, a nie „{expected_title}”. Nic nie odczytałem."
        ));
    }
    let shot = grab(window).map_err(|e| format!("Nie udało się zrobić zrzutu: {e}"))?;
    if shot.image.pixels().all(|p| p.0[..3] == [0, 0, 0]) {
        return Err("Zrzut jest czarny. Ustaw w grze tryb Windowed Fullscreen.".into());
    }
    Ok(shot)
}

fn title(window: HWND) -> String {
    let mut buffer = [0_u16; 256];
    let length = unsafe { GetWindowTextW(window, &mut buffer) };
    String::from_utf16_lossy(&buffer[..usize::try_from(length).unwrap_or(0)])
}

fn grab(window: HWND) -> windows::core::Result<Shot> {
    unsafe {
        let mut rect = RECT::default();
        GetClientRect(window, &mut rect)?;
        let mut origin = POINT::default();
        ClientToScreen(window, &mut origin).ok()?;
        let (width, height) = (rect.right, rect.bottom);
        if width <= 0 || height <= 0 {
            return Ok(Shot {
                image: RgbaImage::new(0, 0),
                origin: (origin.x, origin.y),
            });
        }

        let screen = GetDC(None);
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, bitmap.into());
        let copied = BitBlt(
            memory,
            0,
            0,
            width,
            height,
            Some(screen),
            origin.x,
            origin.y,
            SRCCOPY,
        );
        SelectObject(memory, previous);

        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0_u8; width as usize * height as usize * 4];
        let lines = GetDIBits(
            memory,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        copied?;
        if lines != height {
            return Err(windows::core::Error::from_thread());
        }

        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        Ok(Shot {
            image: RgbaImage::from_raw(width as u32, height as u32, pixels)
                .expect("rozmiar bufora się zgadza"),
            origin: (origin.x, origin.y),
        })
    }
}
