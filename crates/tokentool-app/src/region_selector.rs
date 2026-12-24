use tokentool_core::WindowGeometry;
use tokentool_platform::CaptureRect;

/// Convert persisted logical/saved region geometry into physical Win32 `CaptureRect`.
pub fn initial_capture_rect(saved: Option<WindowGeometry>) -> CaptureRect {
    let g = saved.unwrap_or(WindowGeometry {
        x: 200.0,
        y: 200.0,
        width: 360.0,
        height: 360.0,
    });
    CaptureRect {
        x: g.x.round() as i32,
        y: g.y.round() as i32,
        width: g.width.round().max(240.0) as u32,
        height: g.height.round().max(200.0) as u32,
    }
}
