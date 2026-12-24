#[cfg(windows)]
#[test]
fn test_windows_screen_capture_small_region() {
    let img = tokentool_platform::capture_screen_rect(0, 0, 16, 16)
        .expect("GDI BitBlt screen capture should succeed on Windows");
    assert_eq!(img.dimensions(), (16, 16));
    assert_eq!(img.get_pixel(0, 0)[3], 255, "captured pixels must be opaque");
}

#[test]
fn test_empty_capture_rect_returns_error() {
    assert!(tokentool_platform::capture_screen_rect(0, 0, 0, 16).is_err());
    assert!(tokentool_platform::capture_screen_rect(0, 0, 16, 0).is_err());
}
