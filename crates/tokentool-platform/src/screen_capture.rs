use image::{Rgba, RgbaImage};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ScreenCaptureError {
    #[error("Screen capture failed: {0}")]
    Failed(String),
    #[error("Screen capture is not implemented for this OS yet")]
    UnsupportedOs,
}

/// Capture desktop pixels at physical screen coordinates `(x, y, width, height)`.
/// Supports multi-monitor negative coordinates and HiDPI displays cleanly.
pub fn capture_screen_rect(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<RgbaImage, ScreenCaptureError> {
    if width == 0 || height == 0 {
        return Err(ScreenCaptureError::Failed("empty capture rectangle".into()));
    }
    #[cfg(windows)]
    {
        win_capture_rect(x, y, width, height)
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y, width, height);
        Err(ScreenCaptureError::UnsupportedOs)
    }
}

#[cfg(windows)]
fn win_capture_rect(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<RgbaImage, ScreenCaptureError> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
        DIB_RGB_COLORS, SRCCOPY,
    };

    unsafe {
        let screen_dc = GetDC(HWND::default());
        if screen_dc.is_invalid() {
            return Err(ScreenCaptureError::Failed("GetDC returned null".into()));
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            ReleaseDC(HWND::default(), screen_dc);
            return Err(ScreenCaptureError::Failed(
                "CreateCompatibleDC failed".into(),
            ));
        }
        let bmp = CreateCompatibleBitmap(screen_dc, width as i32, height as i32);
        if bmp.is_invalid() {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(HWND::default(), screen_dc);
            return Err(ScreenCaptureError::Failed(
                "CreateCompatibleBitmap failed".into(),
            ));
        }
        let old = SelectObject(mem_dc, bmp);
        let blt_res = BitBlt(
            mem_dc,
            0,
            0,
            width as i32,
            height as i32,
            screen_dc,
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        );

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [Default::default(); 1],
        };

        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = if blt_res.is_ok() {
            GetDIBits(
                mem_dc,
                bmp,
                0,
                height,
                Some(bgra.as_mut_ptr() as *mut std::ffi::c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };

        SelectObject(mem_dc, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem_dc);
        ReleaseDC(HWND::default(), screen_dc);

        if lines == 0 {
            return Err(ScreenCaptureError::Failed("BitBlt / GetDIBits failed".into()));
        }

        let mut out = RgbaImage::new(width, height);
        for (i, chunk) in bgra.chunks_exact(4).enumerate() {
            out.put_pixel(
                (i as u32) % width,
                (i as u32) / width,
                Rgba([chunk[2], chunk[1], chunk[0], 255]),
            );
        }
        Ok(out)
    }
}
