#[cfg(windows)]
#[test]
fn test_windows_screen_capture_small_region() {
    match tokentool_platform::capture_screen_rect(0, 0, 16, 16) {
        Ok(img) => {
            assert_eq!(img.dimensions(), (16, 16));
            assert_eq!(img.get_pixel(0, 0)[3], 255, "captured pixels must be opaque");
        }
        Err(e)
            if std::env::var_os("CI").is_some()
                || std::env::var_os("GITHUB_ACTIONS").is_some() =>
        {
            eprintln!("Skipping GDI BitBlt assertion on headless Windows CI runner: {e}");
        }
        Err(e) => panic!("GDI BitBlt screen capture should succeed on Windows: {e}"),
    }
}

#[test]
fn test_empty_capture_rect_returns_error() {
    assert!(tokentool_platform::capture_screen_rect(0, 0, 0, 16).is_err());
    assert!(tokentool_platform::capture_screen_rect(0, 0, 16, 0).is_err());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_is_forbidden_ip_comprehensive() {
    use std::net::IpAddr;
    use tokentool_platform::clipboard::is_forbidden_ip;

    let forbidden = [
        "127.0.0.1",
        "::1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "100.64.0.1",
        "169.254.169.254",
        "fe80::1",
        "fc00::1",
        "fd00::1",
        "::ffff:127.0.0.1",
        "::ffff:10.0.0.1",
        "::ffff:169.254.169.254",
        "0.0.0.0",
        "::",
        "224.0.0.1",
        "ff02::1",
        "255.255.255.255",
        "192.0.2.1",
        "198.18.0.1",
        "240.0.0.1",
    ];
    for s in forbidden {
        let ip: IpAddr = s.parse().unwrap();
        assert!(is_forbidden_ip(ip), "expected {s} to be forbidden");
    }

    let allowed = ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"];
    for s in allowed {
        let ip: IpAddr = s.parse().unwrap();
        assert!(!is_forbidden_ip(ip), "expected {s} to be allowed");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_sha256_streaming_and_block_boundaries() {
    use tokentool_platform::dialogs::Sha256;

    let cases: &[(usize, &str)] = &[
        (55, "463eb28e72f82e0a96c0a4cc53690c571281131f672aa229e0d45ae59b598b59"),
        (56, "da2ae4d6b36748f2a318f23e7ab1dfdf45acdc9d049bd80e59de82a60895f562"),
        (64, "fdeab9acf3710362bd2658cdc9a29e8f9c757fcf9811603a8c447cd1d9151108"),
        (130, "8d39b60b9c767c58975b270c1d6b13c9b4507e5aee7ad496a3528e4c7f880721"),
    ];
    for &(len, expected) in cases {
        let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        let mut h = Sha256::new();
        for chunk in data.chunks(13) {
            h.update(chunk);
        }
        assert_eq!(h.finalize_hex(), expected, "SHA-256 mismatch at len={len}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn test_open_local_pdf_rejects_unsafe_paths() {
    use std::path::Path;
    use tokentool_platform::open_local_pdf;

    assert!(open_local_pdf(Path::new(r"\\server\share\rulebook.pdf")).is_err());
    assert!(open_local_pdf(Path::new("malware.exe")).is_err());
    assert!(open_local_pdf(Path::new("notes.txt")).is_err());
    assert!(open_local_pdf(Path::new("__nonexistent_tokentool_file.pdf")).is_err());
}
