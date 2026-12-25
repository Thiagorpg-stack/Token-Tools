use image::{Rgba, RgbaImage};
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

/// Open a native translucent green always-on-top region selector window (pure Win32 GDI,
/// zero OpenGL/winit multi-viewport interaction). Intended to be called on a worker thread.
/// Returns `Ok(Some((captured_image, final_physical_rect)))`, or `Ok(None)` if cancelled.
pub fn open_native_region_selector(
    initial: CaptureRect,
) -> Result<Option<(RgbaImage, CaptureRect)>, ScreenCaptureError> {
    #[cfg(windows)]
    {
        win_open_region_selector(initial)
    }
    #[cfg(not(windows))]
    {
        let _ = initial;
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
        // Deselect `bmp` from `mem_dc` BEFORE calling `GetDIBits` (Win32 GDI contract).
        SelectObject(mem_dc, old);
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

#[cfg(windows)]
fn win_open_region_selector(
    initial: CaptureRect,
) -> Result<Option<(RgbaImage, CaptureRect)>, ScreenCaptureError> {
    use std::cell::Cell;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint, FillRect, FrameRect,
        ScreenToClient, SetBkMode, SetTextColor, DT_CENTER, DT_SINGLELINE, DT_VCENTER, PAINTSTRUCT,
        TRANSPARENT,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetWindowRect, LoadCursorW, PostQuitMessage, RegisterClassExW,
        SetLayeredWindowAttributes, ShowWindow, TranslateMessage, UnregisterClassW, CS_HREDRAW,
        CS_VREDRAW, HMENU, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
        HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_SIZEALL, LWA_ALPHA, MINMAXINFO, MSG, SW_HIDE,
        WM_CLOSE, WM_DESTROY, WM_GETMINMAXINFO, WM_KEYDOWN, WM_LBUTTONUP, WM_NCHITTEST, WM_PAINT,
        WM_RBUTTONUP, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        WS_VISIBLE,
    };

    thread_local! {
        static CAPTURED_RECT: Cell<Option<CaptureRect>> = const { Cell::new(None) };
    }

    fn capture_button_rect(client: &RECT) -> RECT {
        let cx = (client.left + client.right) / 2;
        let btn_w = 210;
        let btn_h = 34;
        let bottom = (client.bottom - 14).max(client.top + btn_h + 4);
        RECT {
            left: (cx - btn_w / 2).max(client.left + 12),
            top: bottom - btn_h,
            right: (cx + btn_w / 2).min(client.right - 12),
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
                    (*mmi).ptMinTrackSize.x = 240;
                    (*mmi).ptMinTrackSize.y = 200;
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

                let btn = capture_button_rect(&rc);
                if point_in_rect(pt, &btn) {
                    return LRESULT(HTCLIENT as isize);
                }

                let border = 12;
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
            WM_LBUTTONUP => {
                let pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                if point_in_rect(pt, &capture_button_rect(&rc)) {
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

                // Translucent green fill (COLORREF is 0x00BBGGRR)
                let fill_brush = CreateSolidBrush(COLORREF(0x0028D010));
                FillRect(hdc, &rc, fill_brush);
                let _ = DeleteObject(fill_brush);

                // Thick dark-green outer border (4px)
                let border_brush = CreateSolidBrush(COLORREF(0x00105008));
                for inset in 0..4 {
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
                let mut btn_rc = capture_button_rect(&rc);
                let btn_brush = CreateSolidBrush(COLORREF(0x00226618));
                FillRect(hdc, &btn_rc, btn_brush);
                let _ = DeleteObject(btn_brush);

                let btn_border = CreateSolidBrush(COLORREF(0x00FFFFFF));
                FrameRect(hdc, &btn_rc, btn_border);
                let _ = DeleteObject(btn_border);

                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLORREF(0x00FFFFFF));
                let mut label: Vec<u16> = "Capture (Enter) | Esc"
                    .encode_utf16()
                    .collect();
                DrawTextW(
                    hdc,
                    &mut label,
                    &mut btn_rc,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );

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

    unsafe {
        let hmod = GetModuleHandleW(None)
            .map_err(|e| ScreenCaptureError::Failed(format!("GetModuleHandleW: {e}")))?;
        let hinst = HINSTANCE(hmod.0);

        let class_name_str = format!(
            "TokenToolRegionSelector_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let class_wide: Vec<u16> = class_name_str.encode_utf16().chain(Some(0)).collect();
        let title_wide: Vec<u16> = "TokenTool Screen Capture"
            .encode_utf16()
            .chain(Some(0))
            .collect();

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
            initial.x,
            initial.y,
            initial.width.max(240) as i32,
            initial.height.max(200) as i32,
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

        let mut msg = MSG::default();
        loop {
            let ret = GetMessageW(&mut msg, HWND::default(), 0, 0);
            if ret.0 <= 0 {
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

    // Wait briefly so Windows DWM finishes removing the translucent window before BitBlt
    std::thread::sleep(std::time::Duration::from_millis(120));
    let img = win_capture_rect(rect.x, rect.y, rect.width, rect.height)?;
    Ok(Some((img, rect)))
}
