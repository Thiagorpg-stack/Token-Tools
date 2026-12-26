#[cfg(windows)]
use image::Rgba;
use image::RgbaImage;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ScreenCaptureError {
    #[error("Screen capture failed: {0}")]
    Failed(String),
    #[error("Screen capture is not implemented for this OS yet")]
    UnsupportedOs,
}

#[derive(Clone, Copy, Debug)]
pub struct CaptureRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

const MAX_CAPTURE_DIM: u32 = 16_384;
const MAX_CAPTURE_PIXELS: u64 = 64_000_000;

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
    if width > MAX_CAPTURE_DIM
        || height > MAX_CAPTURE_DIM
        || (width as u64).saturating_mul(height as u64) > MAX_CAPTURE_PIXELS
    {
        return Err(ScreenCaptureError::Failed(format!(
            "capture rectangle {width}x{height} exceeds safety limits"
        )));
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

/// Open a native translucent green always-on-top region selector window (pure Win32 GDI,
/// zero OpenGL/winit multi-viewport interaction). Intended to be called on a worker thread.
/// Returns `Ok(Some((captured_image, final_physical_rect)))`, or `Ok(None)` if cancelled.
pub fn open_native_region_selector(
    initial: CaptureRect,
) -> Result<Option<(RgbaImage, CaptureRect)>, ScreenCaptureError> {
    open_native_region_selector_localized(initial, "Capture (Enter) | Esc")
}

/// Localized variant of [`open_native_region_selector`] allowing EN/PT-BR button text.
pub fn open_native_region_selector_localized(
    initial: CaptureRect,
    button_label: &str,
) -> Result<Option<(RgbaImage, CaptureRect)>, ScreenCaptureError> {
    #[cfg(windows)]
    {
        win_open_region_selector(initial, button_label)
    }
    #[cfg(not(windows))]
    {
        let _ = (initial, button_label);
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
        DIB_RGB_COLORS, GDI_ERROR, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
    };

    struct ScreenDcGuard(HDC);
    impl Drop for ScreenDcGuard {
        fn drop(&mut self) {
            unsafe {
                ReleaseDC(HWND::default(), self.0);
            }
        }
    }
    struct MemDcGuard(HDC);
    impl Drop for MemDcGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
    struct BitmapGuard(HBITMAP);
    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = DeleteObject(self.0);
            }
        }
    }
    struct SelectGuard {
        dc: HDC,
        old: HGDIOBJ,
        active: bool,
    }
    impl SelectGuard {
        fn deselect(&mut self) {
            if self.active {
                unsafe {
                    SelectObject(self.dc, self.old);
                }
                self.active = false;
            }
        }
    }
    impl Drop for SelectGuard {
        fn drop(&mut self) {
            self.deselect();
        }
    }

    let wi = i32::try_from(width)
        .map_err(|_| ScreenCaptureError::Failed("width overflow".into()))?;
    let hi = i32::try_from(height)
        .map_err(|_| ScreenCaptureError::Failed("height overflow".into()))?;
    let buf_len = (width as usize)
        .checked_mul(height as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| ScreenCaptureError::Failed("capture buffer size overflow".into()))?;

    unsafe {
        let screen_dc = GetDC(HWND::default());
        if screen_dc.is_invalid() {
            return Err(ScreenCaptureError::Failed("GetDC returned null".into()));
        }
        let _screen_guard = ScreenDcGuard(screen_dc);

        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            return Err(ScreenCaptureError::Failed(
                "CreateCompatibleDC failed".into(),
            ));
        }
        let _mem_guard = MemDcGuard(mem_dc);

        let bmp = CreateCompatibleBitmap(screen_dc, wi, hi);
        if bmp.is_invalid() {
            return Err(ScreenCaptureError::Failed(
                "CreateCompatibleBitmap failed".into(),
            ));
        }
        let _bmp_guard = BitmapGuard(bmp);

        let old = SelectObject(mem_dc, bmp);
        if old.is_invalid() || old.0 as isize == GDI_ERROR as isize {
            return Err(ScreenCaptureError::Failed("SelectObject failed".into()));
        }
        let mut select_guard = SelectGuard {
            dc: mem_dc,
            old,
            active: true,
        };

        let blt_res = BitBlt(
            mem_dc,
            0,
            0,
            wi,
            hi,
            screen_dc,
            x,
            y,
            SRCCOPY | CAPTUREBLT,
        );

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: wi,
                biHeight: -hi, // top-down DIB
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

        let mut bgra = vec![0u8; buf_len];
        // Deselect `bmp` from `mem_dc` BEFORE calling `GetDIBits` (Win32 GDI contract).
        select_guard.deselect();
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

        if lines != hi {
            return Err(ScreenCaptureError::Failed(format!(
                "BitBlt / GetDIBits failed (got {lines}/{hi} lines)"
            )));
        }

        let mut out = RgbaImage::new(width, height);
        for (i, chunk) in bgra.as_chunks::<4>().0.iter().enumerate() {
            out.put_pixel(
                (i as u32) % width,
                (i as u32) / width,
                Rgba([chunk[2], chunk[1], chunk[0], 255]),
            );
        }
        Ok(out)
    }
}

#[cfg(windows)]
fn win_open_region_selector(
    initial: CaptureRect,
    button_label: &str,
) -> Result<Option<(RgbaImage, CaptureRect)>, ScreenCaptureError> {
    use std::cell::{Cell, RefCell};
    use std::sync::atomic::{AtomicU64, Ordering};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::DwmFlush;
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateFontW, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect,
        FrameRect, ScreenToClient, SelectObject, SetBkMode, SetTextColor, CLIP_DEFAULT_PRECIS,
        DEFAULT_CHARSET, DEFAULT_QUALITY, DT_CENTER, DT_SINGLELINE, DT_VCENTER, FF_DONTCARE,
        FW_SEMIBOLD, OUT_DEFAULT_PRECIS, PAINTSTRUCT, TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetSystemMetrics, GetWindowRect, LoadCursorW, PostQuitMessage,
        RegisterClassExW, SetForegroundWindow, SetLayeredWindowAttributes, ShowWindow,
        TranslateMessage, UnregisterClassW, CS_HREDRAW, CS_VREDRAW, HMENU, HTBOTTOM,
        HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
        HTTOPRIGHT, IDC_SIZEALL, LWA_ALPHA, MINMAXINFO, MSG, SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, WM_CLOSE, WM_DESTROY,
        WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_NCHITTEST, WM_PAINT,
        WM_RBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        WS_VISIBLE,
    };

    static CLASS_SEQ: AtomicU64 = AtomicU64::new(1);

    thread_local! {
        static CAPTURED_RECT: Cell<Option<CaptureRect>> = const { Cell::new(None) };
        static PRESSED_IN_BUTTON: Cell<bool> = const { Cell::new(false) };
        static BUTTON_LABEL: RefCell<String> = const { RefCell::new(String::new()) };
    }

    fn dpi_scale(hwnd: HWND) -> f32 {
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        if dpi == 0 {
            1.0
        } else {
            (dpi as f32 / 96.0).clamp(1.0, 3.0)
        }
    }

    fn capture_button_rect(hwnd: HWND, client: &RECT) -> RECT {
        let s = dpi_scale(hwnd);
        let cx = (client.left + client.right) / 2;
        let btn_w = (220.0 * s).round() as i32;
        let btn_h = (36.0 * s).round() as i32;
        let margin = (14.0 * s).round() as i32;
        let pad_x = (12.0 * s).round() as i32;
        let bottom = (client.bottom - margin).max(client.top + btn_h + 4);
        RECT {
            left: (cx - btn_w / 2).max(client.left + pad_x),
            top: bottom - btn_h,
            right: (cx + btn_w / 2).min(client.right - pad_x),
            bottom,
        }
    }

    fn point_in_rect(pt: POINT, r: &RECT) -> bool {
        pt.x >= r.left && pt.x <= r.right && pt.y >= r.top && pt.y <= r.bottom
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            wnd_proc_inner(hwnd, msg, wparam, lparam)
        }))
        .unwrap_or_else(|_| DefWindowProcW(hwnd, msg, wparam, lparam))
    }

    unsafe fn wnd_proc_inner(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_GETMINMAXINFO => {
                let mmi = lparam.0 as *mut MINMAXINFO;
                if !mmi.is_null() {
                    let s = dpi_scale(hwnd);
                    (*mmi).ptMinTrackSize.x = (240.0 * s).round() as i32;
                    (*mmi).ptMinTrackSize.y = (200.0 * s).round() as i32;
                }
                LRESULT(0)
            }
            WM_NCHITTEST => {
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);

                let btn = capture_button_rect(hwnd, &rc);
                if point_in_rect(pt, &btn) {
                    return LRESULT(HTCLIENT as isize);
                }

                let border = (12.0 * dpi_scale(hwnd)).round() as i32;
                let left = pt.x < rc.left + border;
                let right = pt.x >= rc.right - border;
                let top = pt.y < rc.top + border;
                let bottom = pt.y >= rc.bottom - border;
                let hit = match (left, right, top, bottom) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCAPTION,
                };
                LRESULT(hit as isize)
            }
            WM_LBUTTONDOWN => {
                let pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let inside = point_in_rect(pt, &capture_button_rect(hwnd, &rc));
                PRESSED_IN_BUTTON.with(|c| c.set(inside));
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let was_pressed = PRESSED_IN_BUTTON.with(|c| c.replace(false));
                if was_pressed {
                    let pt = POINT {
                        x: (lparam.0 & 0xFFFF) as i16 as i32,
                        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                    };
                    let mut rc = RECT::default();
                    let _ = GetClientRect(hwnd, &mut rc);
                    if point_in_rect(pt, &capture_button_rect(hwnd, &rc)) {
                        let mut wr = RECT::default();
                        if GetWindowRect(hwnd, &mut wr).is_ok() {
                            CAPTURED_RECT.with(|c| {
                                c.set(Some(CaptureRect {
                                    x: wr.left,
                                    y: wr.top,
                                    width: (wr.right - wr.left).max(1) as u32,
                                    height: (wr.bottom - wr.top).max(1) as u32,
                                }));
                            });
                        }
                        let _ = ShowWindow(hwnd, SW_HIDE);
                        let _ = DestroyWindow(hwnd);
                    }
                }
                LRESULT(0)
            }
            WM_RBUTTONUP => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                if vk == VK_RETURN.0 {
                    let mut wr = RECT::default();
                    if GetWindowRect(hwnd, &mut wr).is_ok() {
                        CAPTURED_RECT.with(|c| {
                            c.set(Some(CaptureRect {
                                x: wr.left,
                                y: wr.top,
                                width: (wr.right - wr.left).max(1) as u32,
                                height: (wr.bottom - wr.top).max(1) as u32,
                            }));
                        });
                    }
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    let _ = DestroyWindow(hwnd);
                } else if vk == VK_ESCAPE.0 {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let s = dpi_scale(hwnd);

                // Translucent green fill (COLORREF is 0x00BBGGRR)
                let fill_brush = CreateSolidBrush(COLORREF(0x0028D010));
                FillRect(hdc, &rc, fill_brush);
                let _ = DeleteObject(fill_brush);

                // Thick dark-green outer border (DPI-scaled)
                let border_w = (4.0 * s).round().max(2.0) as i32;
                let border_brush = CreateSolidBrush(COLORREF(0x00105008));
                for inset in 0..border_w {
                    let r = RECT {
                        left: rc.left + inset,
                        top: rc.top + inset,
                        right: rc.right - inset,
                        bottom: rc.bottom - inset,
                    };
                    FrameRect(hdc, &r, border_brush);
                }
                let _ = DeleteObject(border_brush);

                // Bottom-center Capture button
                let mut btn_rc = capture_button_rect(hwnd, &rc);
                let btn_brush = CreateSolidBrush(COLORREF(0x00226618));
                FillRect(hdc, &btn_rc, btn_brush);
                let _ = DeleteObject(btn_brush);

                let btn_border = CreateSolidBrush(COLORREF(0x00FFFFFF));
                FrameRect(hdc, &btn_rc, btn_border);
                let _ = DeleteObject(btn_border);

                let font_h = -(14.0 * s).round() as i32;
                let font = CreateFontW(
                    font_h,
                    0,
                    0,
                    0,
                    FW_SEMIBOLD.0 as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET.0 as u32,
                    OUT_DEFAULT_PRECIS.0 as u32,
                    CLIP_DEFAULT_PRECIS.0 as u32,
                    DEFAULT_QUALITY.0 as u32,
                    FF_DONTCARE.0 as u32,
                    w!("Segoe UI"),
                );
                let old_font = if !font.is_invalid() {
                    Some(SelectObject(hdc, font))
                } else {
                    None
                };

                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLORREF(0x00FFFFFF));
                let mut label: Vec<u16> = BUTTON_LABEL.with(|l| {
                    let s = l.borrow();
                    if s.is_empty() {
                        "Capture (Enter) | Esc".encode_utf16().collect()
                    } else {
                        s.encode_utf16().collect()
                    }
                });
                DrawTextW(
                    hdc,
                    &mut label,
                    &mut btn_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

                if let Some(old) = old_font {
                    SelectObject(hdc, old);
                    let _ = DeleteObject(font);
                }

                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    CAPTURED_RECT.with(|c| c.set(None));
    PRESSED_IN_BUTTON.with(|c| c.set(false));
    BUTTON_LABEL.with(|l| *l.borrow_mut() = button_label.to_string());

    unsafe {
        let hmod = GetModuleHandleW(None)
            .map_err(|e| ScreenCaptureError::Failed(format!("GetModuleHandleW: {e}")))?;
        let hinst = HINSTANCE(hmod.0);

        let class_id = CLASS_SEQ.fetch_add(1, Ordering::Relaxed);
        let class_name_str = format!("TokenToolRegionSelector_{class_id}");
        let class_wide: Vec<u16> = class_name_str.encode_utf16().chain(Some(0)).collect();
        let title_wide: Vec<u16> = "TokenTool Screen Capture"
            .encode_utf16()
            .chain(Some(0))
            .collect();

        // Clamp initial rectangle to the virtual desktop so it never spawns off-screen!
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN).max(640);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN).max(480);
        let init_w = (initial.width.max(240) as i32).min(vw);
        let init_h = (initial.height.max(200) as i32).min(vh);
        let init_x = initial.x.clamp(vx, (vx + vw - init_w).max(vx));
        let init_y = initial.y.clamp(vy, (vy + vh - init_h).max(vy));

        let cursor = LoadCursorW(HINSTANCE::default(), IDC_SIZEALL).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst,
            hCursor: cursor,
            lpszClassName: PCWSTR(class_wide.as_ptr()),
            ..Default::default()
        };

        if RegisterClassExW(&wc) == 0 {
            return Err(ScreenCaptureError::Failed(
                "RegisterClassExW failed".into(),
            ));
        }

        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            PCWSTR(class_wide.as_ptr()),
            PCWSTR(title_wide.as_ptr()),
            WS_POPUP | WS_VISIBLE,
            init_x,
            init_y,
            init_w,
            init_h,
            HWND::default(),
            HMENU::default(),
            hinst,
            None,
        )
        .map_err(|e| {
            let _ = UnregisterClassW(PCWSTR(class_wide.as_ptr()), hinst);
            ScreenCaptureError::Failed(format!("CreateWindowExW: {e}"))
        })?;

        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 115, LWA_ALPHA);
        let _ = SetForegroundWindow(hwnd);

        let mut msg = MSG::default();
        loop {
            let ret = GetMessageW(&mut msg, HWND::default(), 0, 0);
            if ret.0 == -1 {
                let _ = DestroyWindow(hwnd);
                break;
            }
            if ret.0 == 0 {
                break;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        let _ = UnregisterClassW(PCWSTR(class_wide.as_ptr()), hinst);
    }

    let Some(rect) = CAPTURED_RECT.with(|c| c.take()) else {
        return Ok(None);
    };

    // Wait for Windows DWM to finish composing the hidden translucent window before BitBlt
    unsafe {
        if DwmFlush().is_err() {
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        let _ = DwmFlush();
    }
    let img = win_capture_rect(rect.x, rect.y, rect.width, rect.height)?;
    Ok(Some((img, rect)))
}
