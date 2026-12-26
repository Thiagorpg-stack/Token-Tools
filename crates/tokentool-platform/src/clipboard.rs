#[cfg(windows)]
use image::Rgba;
use image::RgbaImage;
use std::io::Read;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use thiserror::Error;
#[cfg(windows)]
use tokentool_core::{encode_image_bytes, OutputImageFormat};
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

/// Copy token image (with real alpha via `"PNG"` + `CF_DIBV5` on Windows) AND optional temp file
/// path onto the system clipboard.
pub fn clipboard_copy_token(img: &RgbaImage, temp_file: Option<&Path>) -> Result<(), ClipboardError> {
    #[cfg(windows)]
    {
        let files: Vec<PathBuf> = temp_file.map(|p| vec![p.to_path_buf()]).unwrap_or_default();
        if win_clipboard_set_image_and_files(img, &files).is_ok() {
            return Ok(());
        }
    }
    #[cfg(not(windows))]
    let _ = temp_file;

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

/// Returns `true` if `ip` belongs to any non-public / internal / special-use range that must
/// be blocked for SSRF protection (covers IPv4 private/CGNAT/loopback/link-local/benchmark/
/// reserved and IPv6 loopback/ULA/link-local/site-local/NAT64/6to4/Teredo/mapped/compat).
pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || o[0] == 0 // 0.0.0.0/8 ("this host")
                || (o[0] == 100 && (o[1] & 0b1100_0000) == 64) // CGNAT 100.64.0.0/10
                || (o[0] == 192 && o[1] == 0 && (o[2] == 0 || o[2] == 2)) // 192.0.0.0/24 IETF protocol & 192.0.2.0/24 TEST-NET-1
                || (o[0] == 198 && o[1] == 51 && o[2] == 100) // 198.51.100.0/24 TEST-NET-2
                || (o[0] == 203 && o[1] == 0 && o[2] == 113) // 203.0.113.0/24 TEST-NET-3
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19)) // 198.18.0.0/15 benchmarking
                || o[0] >= 240 // 240.0.0.0/4 reserved
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_forbidden_ip(IpAddr::V4(v4));
            }
            if let Some(v4) = v6.to_ipv4() {
                return is_forbidden_ip(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
                || (seg[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                || (seg[0] & 0xffc0) == 0xfec0 // deprecated site-local fec0::/10
                || (seg[0] == 0x0064 && seg[1] == 0xff9b) // NAT64 64:ff9b::/96 & 64:ff9b:1::/48
                || seg[0] == 0x2002 // 6to4 2002::/16
                || (seg[0] == 0x2001 && seg[1] == 0x0000) // Teredo 2001::/32
        }
    }
}

fn is_forbidden_hostname(host: &str) -> bool {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    lower.is_empty()
        || lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
}

/// Custom `ureq::Resolver` that validates DNS results inside `ureq`'s own resolution step,
/// eliminating DNS-rebinding TOCTOU windows between pre-validation and socket connect.
pub(crate) struct SafePublicResolver;

impl ureq::Resolver for SafePublicResolver {
    fn resolve(&self, netloc: &str) -> std::io::Result<Vec<SocketAddr>> {
        let host = if netloc.starts_with('[') {
            let end = netloc.find(']').ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "Invalid IPv6 netloc")
            })?;
            &netloc[1..end]
        } else if let Some((h, _)) = netloc.rsplit_once(':') {
            h
        } else {
            netloc
        };
        if is_forbidden_hostname(host) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "Local/internal hosts are blocked",
            ));
        }
        let addrs: Vec<SocketAddr> = netloc.to_socket_addrs()?.collect();
        if addrs.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "Host resolved to no addresses",
            ));
        }
        for addr in &addrs {
            if is_forbidden_ip(addr.ip()) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("Private/internal IP target blocked: {}", addr.ip()),
                ));
            }
        }
        Ok(addrs)
    }
}

/// Resolve a `Location` redirect header (absolute `http(s)://`, scheme-relative `//host/...`,
/// or relative `/path` / `path`) against `base_url`.
pub(crate) fn resolve_redirect_url(base_url: &str, location: &str) -> Result<String, String> {
    let loc = location.trim();
    if loc.starts_with("http://") || loc.starts_with("https://") {
        return Ok(loc.to_string());
    }
    let (scheme, rest) = if let Some(r) = base_url.strip_prefix("https://") {
        ("https", r)
    } else if let Some(r) = base_url.strip_prefix("http://") {
        ("http", r)
    } else {
        return Err("Unsupported base URL scheme".to_string());
    };
    if loc.starts_with("//") {
        return Ok(format!("{scheme}:{loc}"));
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let origin = format!("{scheme}://{}", &rest[..authority_end]);
    if loc.starts_with('/') {
        return Ok(format!("{origin}{loc}"));
    }
    let path_part = &rest[authority_end..];
    let path_only = path_part.split(['?', '#']).next().unwrap_or("/");
    let dir = match path_only.rfind('/') {
        Some(idx) => &path_only[..=idx],
        None => "/",
    };
    Ok(format!("{origin}{dir}{loc}"))
}

fn validate_public_http_url_syntax(url: &str) -> Result<(), ClipboardError> {
    let rest = if let Some(r) = url.strip_prefix("https://") {
        r
    } else if let Some(r) = url.strip_prefix("http://") {
        r
    } else {
        return Err(ClipboardError::Network(
            "Only http:// and https:// URLs are allowed".into(),
        ));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('\\') {
        return Err(ClipboardError::Network("Invalid backslash in URL authority".into()));
    }
    let host_port = authority.rsplit('@').next().unwrap_or(authority);
    if host_port.is_empty() {
        return Err(ClipboardError::Network("Missing host in URL".into()));
    }
    let host = if host_port.starts_with('[') {
        let end = host_port
            .find(']')
            .ok_or_else(|| ClipboardError::Network("Invalid IPv6 host".into()))?;
        let after = &host_port[end + 1..];
        if !after.is_empty() {
            let p_str = after
                .strip_prefix(':')
                .ok_or_else(|| ClipboardError::Network("Invalid IPv6 port suffix".into()))?;
            if p_str.parse::<u16>().is_err() {
                return Err(ClipboardError::Network("Invalid IPv6 port".into()));
            }
        }
        &host_port[1..end]
    } else if let Some((h, p_str)) = host_port.rsplit_once(':') {
        if p_str.parse::<u16>().is_err() {
            return Err(ClipboardError::Network("Invalid port in URL".into()));
        }
        h
    } else {
        host_port
    };
    if is_forbidden_hostname(host) {
        return Err(ClipboardError::Network(
            "Local/internal hosts are blocked for URL paste".into(),
        ));
    }
    Ok(())
}

pub fn fetch_image_from_url(url: &str) -> Result<RgbaImage, ClipboardError> {
    let deadline = Instant::now() + Duration::from_secs(30);
    let agent = ureq::AgentBuilder::new()
        .resolver(SafePublicResolver)
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(15))
        .timeout(Duration::from_secs(30))
        .redirects(0)
        .build();

    let mut current_url = url.to_string();
    let mut final_resp = None;
    for _ in 0..=MAX_URL_REDIRECTS {
        if Instant::now() >= deadline {
            return Err(ClipboardError::Network("URL fetch timed out".into()));
        }
        validate_public_http_url_syntax(&current_url)?;
        let resp = agent
            .get(&current_url)
            .call()
            .map_err(|e| ClipboardError::Network(e.to_string()))?;
        let status = resp.status();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = resp
                .header("location")
                .ok_or_else(|| ClipboardError::Network("Redirect missing Location header".into()))?;
            current_url = resolve_redirect_url(&current_url, loc)
                .map_err(ClipboardError::Network)?;
            continue;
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

    const MAX_HDROP_FILES: u32 = 4096;
    const MAX_HDROP_PATH_CHARS: u32 = 32_768;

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
            let hdrop = HDROP(handle.0);
            let count = DragQueryFileW(hdrop, u32::MAX, None).min(MAX_HDROP_FILES);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, None);
                if len == 0 || len > MAX_HDROP_PATH_CHARS {
                    continue;
                }
                let Some(alloc_len) = len.checked_add(1).and_then(|v| usize::try_from(v).ok()) else {
                    continue;
                };
                let mut buf = vec![0u16; alloc_len];
                let copied = DragQueryFileW(hdrop, i, Some(&mut buf)) as usize;
                if copied > 0 && copied <= buf.len() {
                    let s = String::from_utf16_lossy(&buf[..copied]);
                    let p = PathBuf::from(s);
                    if !is_unsafe_unc_path(&p) {
                        out.push(p);
                    }
                }
            }
        }
        Some(out)
    }
}

#[cfg(windows)]
pub(crate) fn build_hdrop_bytes(files: &[PathBuf]) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::DROPFILES;
    let header_size = std::mem::size_of::<DROPFILES>();
    let mut wide: Vec<u16> = Vec::new();
    for f in files {
        wide.extend(f.as_os_str().encode_wide());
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
pub(crate) fn build_dib_bytes(img: &RgbaImage) -> Result<Vec<u8>, ClipboardError> {
    use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
    let (w, h) = img.dimensions();
    let wi = i32::try_from(w).map_err(|_| ClipboardError::Image("Width overflow".into()))?;
    let hi = i32::try_from(h).map_err(|_| ClipboardError::Image("Height overflow".into()))?;
    let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let pixel_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| ClipboardError::Image("DIB size overflow".into()))?;
    let size_img = u32::try_from(pixel_bytes)
        .map_err(|_| ClipboardError::Image("DIB biSizeImage overflow".into()))?;
    let mut buf = vec![0u8; hdr_size + pixel_bytes];
    let hdr = BITMAPINFOHEADER {
        biSize: hdr_size as u32,
        biWidth: wi,
        biHeight: hi, // bottom-up DIB for maximum Windows app compatibility
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: size_img,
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
    Ok(buf)
}

/// Build a `BITMAPV5HEADER` (`CF_DIBV5`) buffer with explicit BGRA alpha bitfields so Windows
/// browsers, Discord, Photoshop, and VTTs preserve real transparency on paste and drag-drop.
#[cfg(windows)]
pub(crate) fn build_dibv5_bytes(img: &RgbaImage) -> Result<Vec<u8>, ClipboardError> {
    use windows::Win32::Graphics::Gdi::{BITMAPV5HEADER, BI_BITFIELDS};
    let (w, h) = img.dimensions();
    let wi = i32::try_from(w).map_err(|_| ClipboardError::Image("Width overflow".into()))?;
    let hi = i32::try_from(h).map_err(|_| ClipboardError::Image("Height overflow".into()))?;
    let hdr_size = std::mem::size_of::<BITMAPV5HEADER>();
    let pixel_bytes = (w as usize)
        .checked_mul(h as usize)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| ClipboardError::Image("DIBV5 size overflow".into()))?;
    let size_img = u32::try_from(pixel_bytes)
        .map_err(|_| ClipboardError::Image("DIBV5 bV5SizeImage overflow".into()))?;
    let mut buf = vec![0u8; hdr_size + pixel_bytes];
    let hdr = BITMAPV5HEADER {
        bV5Size: hdr_size as u32,
        bV5Width: wi,
        bV5Height: hi,
        bV5Planes: 1,
        bV5BitCount: 32,
        bV5Compression: BI_BITFIELDS,
        bV5SizeImage: size_img,
        bV5RedMask: 0x00FF_0000,
        bV5GreenMask: 0x0000_FF00,
        bV5BlueMask: 0x0000_00FF,
        bV5AlphaMask: 0xFF00_0000,
        bV5CSType: 0x7352_4742, // LCS_sRGB ("sRGB")
        bV5Intent: 4,           // LCS_GM_IMAGES
        ..Default::default()
    };
    unsafe {
        std::ptr::copy_nonoverlapping(
            (&hdr as *const BITMAPV5HEADER) as *const u8,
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
    Ok(buf)
}

#[cfg(windows)]
pub(crate) fn png_clipboard_format() -> u32 {
    unsafe {
        windows::Win32::System::DataExchange::RegisterClipboardFormatW(windows::core::w!("PNG"))
    }
}

#[cfg(windows)]
pub(crate) unsafe fn alloc_hglobal(data: &[u8]) -> Result<windows::Win32::Foundation::HGLOBAL, ClipboardError> {
    use windows::Win32::Foundation::GlobalFree;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    if data.is_empty() {
        return Err(ClipboardError::Access("Refusing empty HGLOBAL allocation".into()));
    }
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
    use windows::Win32::System::Ole::{CF_DIB, CF_DIBV5, CF_HDROP};

    let png_bytes = encode_image_bytes(img, OutputImageFormat::Png).ok();
    let dibv5_bytes = build_dibv5_bytes(img)?;
    let dib_bytes = build_dib_bytes(img)?;
    let hdrop_bytes = if files.is_empty() {
        None
    } else {
        Some(build_hdrop_bytes(files))
    };

    unsafe {
        let mut opened = false;
        for attempt in 0..5 {
            if OpenClipboard(HWND::default()).is_ok() {
                opened = true;
                break;
            }
            if attempt < 4 {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        if !opened {
            return Err(ClipboardError::Access("OpenClipboard failed after retries".into()));
        }
        let _guard = ClipboardGuard;
        EmptyClipboard().map_err(|e| ClipboardError::Access(format!("EmptyClipboard: {e}")))?;

        if let Some(ref hb) = hdrop_bytes {
            let h_files = alloc_hglobal(hb)?;
            if SetClipboardData(CF_HDROP.0 as u32, HANDLE(h_files.0)).is_err() {
                let _ = GlobalFree(h_files);
                return Err(ClipboardError::Access("SetClipboardData(CF_HDROP) failed".into()));
            }
        }

        // Publish registered "PNG" first so alpha-aware targets prefer exact RGBA PNG.
        if let Some(ref png) = png_bytes {
            let fmt_png = png_clipboard_format();
            if fmt_png != 0 {
                let h_png = alloc_hglobal(png)?;
                if SetClipboardData(fmt_png, HANDLE(h_png.0)).is_err() {
                    let _ = GlobalFree(h_png);
                }
            }
        }

        let h_dibv5 = alloc_hglobal(&dibv5_bytes)?;
        if SetClipboardData(CF_DIBV5.0 as u32, HANDLE(h_dibv5.0)).is_err() {
            let _ = GlobalFree(h_dibv5);
        }

        let h_dib = alloc_hglobal(&dib_bytes)?;
        if SetClipboardData(CF_DIB.0 as u32, HANDLE(h_dib.0)).is_err() {
            let _ = GlobalFree(h_dib);
            return Err(ClipboardError::Access("SetClipboardData(CF_DIB) failed".into()));
        }
    }
    Ok(())
}
