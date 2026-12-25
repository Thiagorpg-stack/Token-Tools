use image::{Rgba, RgbaImage};
use std::io::Read;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;
use thiserror::Error;
use tokentool_core::{decode_rgba_from_bytes, is_unsafe_unc_path, search_url};

const MAX_URL_IMAGE_BYTES: u64 = 25 * 1024 * 1024;
const MAX_URL_REDIRECTS: usize = 3;

#[derive(Debug, Error)]
pub enum ClipboardError {
    #[error("Clipboard error: {0}")]
    Access(String),
    #[error("Network fetch error: {0}")]
    Network(String),
    #[error("Image decode error: {0}")]
    Image(String),
}

pub enum ClipboardPayload {
    Files(Vec<PathBuf>),
    Image(RgbaImage),
    ImageFromUrl {
        image: RgbaImage,
        suggested_name: String,
    },
    Empty,
}

/// Copy both token image AND optional temp file path onto the system clipboard.
pub fn clipboard_copy_token(img: &RgbaImage, temp_file: Option<&Path>) -> Result<(), ClipboardError> {
    #[cfg(windows)]
    {
        if let Some(file) = temp_file {
            if win_clipboard_set_image_and_files(img, &[file.to_path_buf()]).is_ok() {
                return Ok(());
            }
        }
    }

    let mut cb = arboard::Clipboard::new().map_err(|e| ClipboardError::Access(e.to_string()))?;
    let (w, h) = img.dimensions();
    cb.set_image(arboard::ImageData {
        width: w as usize,
        height: h as usize,
        bytes: std::borrow::Cow::Borrowed(img.as_raw()),
    })
    .map_err(|e| ClipboardError::Access(e.to_string()))
}

/// Read system clipboard in TokenTool priority order: Files (CF_HDROP) -> Image -> HTTP(S) URL.
pub fn clipboard_paste() -> Result<ClipboardPayload, ClipboardError> {
    #[cfg(windows)]
    {
        if let Some(files) = win_clipboard_get_files() {
            if !files.is_empty() {
                return Ok(ClipboardPayload::Files(files));
            }
        }
    }

    let mut cb = arboard::Clipboard::new().map_err(|e| ClipboardError::Access(e.to_string()))?;
    if let Ok(img_data) = cb.get_image() {
        let w = img_data.width as u32;
        let h = img_data.height as u32;
        if let Some(rgba) = RgbaImage::from_raw(w, h, img_data.bytes.into_owned()) {
            return Ok(ClipboardPayload::Image(rgba));
        }
    }

    if let Ok(text) = cb.get_text() {
        let trimmed = text.trim();
        if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            let image = fetch_image_from_url(trimmed)?;
            let suggested_name = search_url(trimmed);
            return Ok(ClipboardPayload::ImageFromUrl {
                image,
                suggested_name,
            });
        }
        let as_path = PathBuf::from(trimmed.trim_matches('"'));
        // Block UNC/SMB network paths (`\\server\share`) to prevent outbound NTLM hash leaks on Windows.
        if !is_unsafe_unc_path(&as_path) && as_path.is_file() {
            return Ok(ClipboardPayload::Files(vec![as_path]));
        }
    }

    Ok(ClipboardPayload::Empty)
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64) // CGNAT 100.64.0.0/10
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_forbidden_ip(IpAddr::V4(v4));
            }
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg0 & 0xfe00) == 0xfc00 // unique local fc00::/7
                || (seg0 & 0xffc0) == 0xfe80 // link-local fe80::/10
        }
    }
}

fn validate_public_http_url(url: &str) -> Result<(), ClipboardError> {
    let (default_port, rest) = if let Some(r) = url.strip_prefix("https://") {
        (443u16, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (80u16, r)
    } else {
        return Err(ClipboardError::Network(
            "Only http:// and https:// URLs are allowed".into(),
        ));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    if host_port.is_empty() {
        return Err(ClipboardError::Network("Missing host in URL".into()));
    }
    let (host, port) = if host_port.starts_with('[') {
        let end = host_port
            .find(']')
            .ok_or_else(|| ClipboardError::Network("Invalid IPv6 host".into()))?;
        let h = &host_port[1..end];
        let p = host_port[end + 1..]
            .strip_prefix(':')
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(default_port);
        (h, p)
    } else if let Some((h, p_str)) = host_port.rsplit_once(':') {
        let p = p_str
            .parse::<u16>()
            .map_err(|_| ClipboardError::Network("Invalid port in URL".into()))?;
        (h, p)
    } else {
        (host_port, default_port)
    };

    let lower_host = host.to_ascii_lowercase();
    if lower_host == "localhost"
        || lower_host.ends_with(".localhost")
        || lower_host.ends_with(".local")
        || lower_host.ends_with(".internal")
    {
        return Err(ClipboardError::Network(
            "Local/internal hosts are blocked for URL paste".into(),
        ));
    }

    let addrs: Vec<_> = (host, port)
        .to_socket_addrs()
        .map_err(|e| ClipboardError::Network(format!("DNS resolution failed: {e}")))?
        .collect();
    if addrs.is_empty() {
        return Err(ClipboardError::Network("Host resolved to no addresses".into()));
    }
    for addr in addrs {
        if is_forbidden_ip(addr.ip()) {
            return Err(ClipboardError::Network(
                "Private, loopback, or link-local IP targets are blocked".into(),
            ));
        }
    }
    Ok(())
}

pub fn fetch_image_from_url(url: &str) -> Result<RgbaImage, ClipboardError> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(12))
        .timeout(Duration::from_secs(20))
        .redirects(0)
        .build();

    let mut current_url = url.to_string();
    let mut final_resp = None;
    for _ in 0..=MAX_URL_REDIRECTS {
        validate_public_http_url(&current_url)?;
        let resp = agent
            .get(&current_url)
            .call()
            .map_err(|e| ClipboardError::Network(e.to_string()))?;
        let status = resp.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = resp
                .header("location")
                .ok_or_else(|| ClipboardError::Network("Redirect missing Location header".into()))?;
            if loc.starts_with("http://") || loc.starts_with("https://") {
                current_url = loc.to_string();
                continue;
            }
            return Err(ClipboardError::Network(
                "Only absolute http(s) redirects are supported".into(),
            ));
        }
        final_resp = Some(resp);
        break;
    }

    let resp = final_resp.ok_or_else(|| ClipboardError::Network("Too many redirects".into()))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_URL_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ClipboardError::Network(e.to_string()))?;
    if bytes.len() as u64 > MAX_URL_IMAGE_BYTES {
        return Err(ClipboardError::Network(format!(
            "Remote image exceeds {} MB safety limit",
            MAX_URL_IMAGE_BYTES / (1024 * 1024)
        )));
    }
    decode_rgba_from_bytes(&bytes).map_err(ClipboardError::Image)
}

#[cfg(windows)]
struct ClipboardGuard;

#[cfg(windows)]
impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::System::DataExchange::CloseClipboard();
        }
    }
}

#[cfg(windows)]
fn win_clipboard_get_files() -> Option<Vec<PathBuf>> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::DataExchange::{
        GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_err() {
            return None;
        }
        if OpenClipboard(HWND::default()).is_err() {
            return None;
        }
        let _guard = ClipboardGuard;
        let mut out = Vec::new();
        if let Ok(handle) = GetClipboardData(CF_HDROP.0 as u32) {
            let hdrop = HDROP(handle.0 as *mut std::ffi::c_void);
            let count = DragQueryFileW(hdrop, u32::MAX, None);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len > 0 {
                    let mut buf = vec![0u16; (len + 1) as usize];
                    DragQueryFileW(hdrop, i, Some(&mut buf));
                    let s = String::from_utf16_lossy(&buf[..len as usize]);
                    out.push(PathBuf::from(s));
                }
            }
        }
        Some(out)
    }
}

#[cfg(windows)]
pub(crate) fn build_hdrop_bytes(files: &[PathBuf]) -> Vec<u8> {
    use windows::Win32::UI::Shell::DROPFILES;
    let header_size = std::mem::size_of::<DROPFILES>();
    let mut wide: Vec<u16> = Vec::new();
    for f in files {
        let s = f.to_string_lossy();
        wide.extend(s.encode_utf16());
        wide.push(0);
    }
    wide.push(0); // double NUL terminator

    let mut buf = vec![0u8; header_size + wide.len() * 2];
    let header = DROPFILES {
        pFiles: header_size as u32,
        pt: windows::Win32::Foundation::POINT { x: 0, y: 0 },
        fNC: windows::Win32::Foundation::FALSE,
        fWide: windows::Win32::Foundation::TRUE,
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&header as *const DROPFILES) as *const u8,
            buf.as_mut_ptr(),
            header_size,
        );
        std::ptr::copy_nonoverlapping(
            wide.as_ptr() as *const u8,
            buf.as_mut_ptr().add(header_size),
            wide.len() * 2,
        );
    }
    buf
}

#[cfg(windows)]
pub(crate) fn build_dib_bytes(img: &RgbaImage) -> Vec<u8> {
    use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
    let (w, h) = img.dimensions();
    let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let pixel_bytes = (w as usize) * (h as usize) * 4;
    let mut buf = vec![0u8; hdr_size + pixel_bytes];
    let hdr = BITMAPINFOHEADER {
        biSize: hdr_size as u32,
        biWidth: w as i32,
        biHeight: h as i32, // bottom-up DIB for maximum Windows app compatibility
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixel_bytes as u32,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&hdr as *const BITMAPINFOHEADER) as *const u8,
            buf.as_mut_ptr(),
            hdr_size,
        );
    }
    let mut off = hdr_size;
    for y in (0..h).rev() {
        for x in 0..w {
            let Rgba([r, g, b, a]) = *img.get_pixel(x, y);
            buf[off] = b;
            buf[off + 1] = g;
            buf[off + 2] = r;
            buf[off + 3] = a;
            off += 4;
        }
    }
    buf
}

#[cfg(windows)]
pub(crate) unsafe fn alloc_hglobal(data: &[u8]) -> Result<windows::Win32::Foundation::HGLOBAL, ClipboardError> {
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    let hglobal = GlobalAlloc(GMEM_MOVEABLE, data.len())
        .map_err(|e| ClipboardError::Access(e.to_string()))?;
    let ptr = GlobalLock(hglobal);
    if ptr.is_null() {
        let _ = GlobalFree(hglobal);
        return Err(ClipboardError::Access("GlobalLock failed".into()));
    }
    std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
    let _ = GlobalUnlock(hglobal);
    Ok(hglobal)
}

#[cfg(windows)]
fn win_clipboard_set_image_and_files(img: &RgbaImage, files: &[PathBuf]) -> Result<(), ClipboardError> {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
    use windows::Win32::System::DataExchange::{EmptyClipboard, OpenClipboard, SetClipboardData};
    use windows::Win32::System::Ole::{CF_DIB, CF_HDROP};

    let hdrop_bytes = build_hdrop_bytes(files);
    let dib_bytes = build_dib_bytes(img);

    unsafe {
        OpenClipboard(HWND::default()).map_err(|e| ClipboardError::Access(e.to_string()))?;
        let _guard = ClipboardGuard;
        let _ = EmptyClipboard();

        let h_files = alloc_hglobal(&hdrop_bytes)?;
        if SetClipboardData(CF_HDROP.0 as u32, HANDLE(h_files.0)).is_err() {
            let _ = GlobalFree(h_files);
            return Err(ClipboardError::Access("SetClipboardData(CF_HDROP) failed".into()));
        }

        let h_dib = alloc_hglobal(&dib_bytes)?;
        if SetClipboardData(CF_DIB.0 as u32, HANDLE(h_dib.0)).is_err() {
            let _ = GlobalFree(h_dib);
            return Err(ClipboardError::Access("SetClipboardData(CF_DIB) failed".into()));
        }
    }
    Ok(())
}
