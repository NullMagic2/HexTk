use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn cf_unicodetext_roundtrip_and_crlf_normalization() {
    let src = "Hello\nWorld\r\nOlá 🚀\nLine4";
    let encoded = encode_cf_unicodetext(src);
    // Must end with UTF-16LE NUL terminator.
    assert!(encoded.len() >= 2);
    assert_eq!(&encoded[encoded.len() - 2..], &[0, 0]);
    // Must contain CRLF for every newline without doubling existing CRLF.
    let units: Vec<u16> = encoded
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    let raw_win = String::from_utf16(&units).unwrap();
    assert_eq!(raw_win, "Hello\r\nWorld\r\nOlá 🚀\r\nLine4");
    assert_eq!(decode_cf_unicodetext(&encoded), "Hello\nWorld\nOlá 🚀\nLine4");
}

#[test]
fn cf_html_byte_offset_framing_with_utf8_roundtrip() {
    let fragment = "<p>HexTk <b>café 🚀</b> &amp; Win32</p>";
    let framed = encode_cf_html(fragment);
    let text = std::str::from_utf8(&framed).unwrap();
    assert!(text.starts_with("Version:0.9\r\nStartHTML:"));
    assert!(text.contains("<!--StartFragment-->"));
    assert!(text.contains("<!--EndFragment-->"));
    assert_eq!(decode_cf_html(&framed).unwrap(), fragment);

    // Also parse real-world Chromium-style CF_HTML with SourceURL header (exact byte offsets).
    let body = "<html>\r\n<body>\r\n<!--StartFragment--><span>hi</span><!--EndFragment-->\r\n</body>\r\n</html>";
    let header_stub = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\nSourceURL:https://example.com/\r\n";
    let sh = header_stub.len();
    let sf = sh + body.find("<span>hi</span>").unwrap();
    let ef = sf + "<span>hi</span>".len();
    let eh = sh + body.len();
    let chromium = format!(
        "Version:0.9\r\nStartHTML:{sh:010}\r\nEndHTML:{eh:010}\r\nStartFragment:{sf:010}\r\nEndFragment:{ef:010}\r\nSourceURL:https://example.com/\r\n{body}"
    );
    assert_eq!(decode_cf_html(chromium.as_bytes()).unwrap(), "<span>hi</span>");

    // Marker fallback when StartFragment/EndFragment headers are negative/omitted.
    let marker_only = "Version:0.9\r\nStartHTML:-1\r\nEndHTML:-1\r\n<html><body><!--StartFragment--><em>ok</em><!--EndFragment--></body></html>";
    assert_eq!(decode_cf_html(marker_only.as_bytes()).unwrap(), "<em>ok</em>");
}

#[test]
fn png_and_dib_and_dibv5_roundtrip() {
    let dims = PixelDimensions::new(2, 2).unwrap();
    let pixels = vec![
        RgbaPixel::new(255, 0, 0, 255),
        RgbaPixel::new(0, 255, 0, 180),
        RgbaPixel::new(0, 0, 255, 90),
        RgbaPixel::new(255, 255, 255, 0),
    ];
    let png = encode_png_rgba(dims, &pixels, RgbProfile::Srgb, PngEncodeOptions::default())
        .unwrap()
        .into_bytes();

    // PNG -> CF_DIB -> PNG -> RGBA.
    let dib = png_to_dib(&png).unwrap();
    assert_eq!(dib.len(), DIB_HEADER_SIZE + 2 * 2 * 4);
    let round_png = dib_to_png(&dib).unwrap();
    let decoded = decode_png_rgba(&round_png, PngDecodeOptions::pixbuf()).unwrap();
    assert_eq!(decoded.dimensions(), dims);
    assert_eq!(decoded.pixels(), pixels.as_slice());

    // PNG -> CF_DIBV5 -> RGBA.
    let dibv5 = png_to_dibv5(&png).unwrap();
    assert_eq!(dibv5.len(), DIBV5_HEADER_SIZE + 2 * 2 * 4);
    let (d5_dims, d5_pixels) = dib_to_rgba(&dibv5).unwrap();
    assert_eq!(d5_dims, dims);
    assert_eq!(d5_pixels, pixels);

    // Legacy 24-bpp DIB with 4-byte row padding (3x1 image: 9 bytes -> padded to 12 bytes).
    let mut dib24 = Vec::new();
    dib24.extend_from_slice(&(DIB_HEADER_SIZE as u32).to_le_bytes());
    dib24.extend_from_slice(&3i32.to_le_bytes());
    dib24.extend_from_slice(&(-1i32).to_le_bytes()); // top-down
    dib24.extend_from_slice(&1u16.to_le_bytes());
    dib24.extend_from_slice(&24u16.to_le_bytes());
    dib24.extend_from_slice(&BI_RGB.to_le_bytes());
    dib24.extend_from_slice(&[0u8; 20]);
    // BGR pixels + 3 padding bytes = 12 bytes.
    dib24.extend_from_slice(&[10, 20, 30, 40, 50, 60, 70, 80, 90, 0, 0, 0]);
    let (d24, p24) = dib_to_rgba(&dib24).unwrap();
    assert_eq!(d24, PixelDimensions::new(3, 1).unwrap());
    assert_eq!(
        p24,
        vec![
            RgbaPixel::new(30, 20, 10, 255),
            RgbaPixel::new(60, 50, 40, 255),
            RgbaPixel::new(90, 80, 70, 255),
        ]
    );
}

#[test]
fn cf_hdrop_and_uri_list_roundtrip_with_spaces_unicode_and_unc() {
    let paths = vec![
        r"C:\Users\Alice Smith\report #1.pdf".to_owned(),
        r"D:\Projetos\café\notas.txt".to_owned(),
        r"\\fileserver\shared\build 2026\app.exe".to_owned(),
    ];
    let hdrop = encode_cf_hdrop(&paths);
    assert_eq!(decode_cf_hdrop(&hdrop).unwrap(), paths);

    let uri_list = hdrop_to_uri_list(&hdrop).unwrap();
    let uri_str = std::str::from_utf8(&uri_list).unwrap();
    assert!(uri_str.contains("file:///C:/Users/Alice%20Smith/report%20%231.pdf\r\n"));
    assert!(uri_str.contains("file://fileserver/shared/build%202026/app.exe\r\n"));

    let round_hdrop = uri_list_to_hdrop(&uri_list).unwrap();
    assert_eq!(decode_cf_hdrop(&round_hdrop).unwrap(), paths);
}

#[test]
fn delayed_rendering_registry_and_live_change_fanout() {
    let bridge = Win32ClipboardBridge::default();
    let events_seen = Arc::new(AtomicUsize::new(0));
    let counter = events_seen.clone();
    let sub_id = bridge.subscribe_changes(Arc::new(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
    }));

    let render_calls = Arc::new(AtomicUsize::new(0));
    let render_calls_cb = render_calls.clone();
    let provider: Win32RenderProvider = Arc::new(move |mime| {
        render_calls_cb.fetch_add(1, Ordering::SeqCst);
        match mime {
            "text/plain;charset=utf-8" => Ok(b"lazy hello\nwin32".to_vec()),
            "text/html" => Ok(b"<b>lazy</b>".to_vec()),
            "application/x-hextk-custom" => Ok(b"custom-blob".to_vec()),
            _ => Err(clip_err(ErrorKind::NotFound, "unsupported")),
        }
    });

    let lost_flag = Arc::new(AtomicUsize::new(0));
    let lost_flag_cb = lost_flag.clone();
    let generation = bridge
        .set_local_offer(
            vec![
                "text/plain;charset=utf-8".into(),
                "text/html".into(),
                "application/x-hextk-custom".into(),
            ],
            true,
            HashMap::new(),
            Some(provider),
            Some(Arc::new(move |_| {
                lost_flag_cb.fetch_add(1, Ordering::SeqCst);
            })),
        )
        .unwrap();
    assert!(bridge.owns_selection());
    assert!(bridge.owns_generation(generation));
    assert_eq!(render_calls.load(Ordering::SeqCst), 0);

    // Trigger delayed WM_RENDERFORMAT for CF_UNICODETEXT.
    let rendered_text = bridge.handle_render_format(CF_UNICODETEXT).unwrap();
    assert_eq!(decode_cf_unicodetext(&rendered_text), "lazy hello\nwin32");
    assert_eq!(render_calls.load(Ordering::SeqCst), 1);

    // Trigger WM_RENDERALLFORMATS for remaining unrendered formats (HTML + custom).
    let remaining = bridge.handle_render_all_formats().unwrap();
    assert_eq!(remaining, 2);
    assert_eq!(render_calls.load(Ordering::SeqCst), 3);

    // External app takes over via WM_CLIPBOARDUPDATE.
    bridge.inject_external_formats(42, vec![(CF_UNICODETEXT, encode_cf_unicodetext("from notepad"))]);
    assert!(!bridge.owns_selection());
    assert_eq!(lost_flag.load(Ordering::SeqCst), 1);
    assert_eq!(bridge.read_mime("UTF8_STRING").unwrap(), b"from notepad");
    assert!(bridge.available_mimes().iter().any(|m| m == "text/plain;charset=utf-8"));
    assert!(events_seen.load(Ordering::SeqCst) >= 4);

    assert!(bridge.unsubscribe_changes(sub_id));
    assert!(!bridge.drain_events().is_empty());
}
