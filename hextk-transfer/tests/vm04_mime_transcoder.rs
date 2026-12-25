//! Integration test: VM04 Zero-Temp-File Pluggable MIME Transcoder Pipeline.

#![deny(unsafe_code)]

use hex_toolkit::png::{PngDecodeOptions, decode_png_rgba};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use hextk_transfer::{
    MIME_HTML_FRAGMENT, MIME_IMAGE_BMP, MIME_IMAGE_DIB, MIME_IMAGE_PNG, MIME_TEXT_HTML,
    MIME_TEXT_PLAIN_UTF8, MIME_TEXT_URI_LIST, MIME_TEXT_UTF16_LE, MIME_UTF8_STRING, MimeRegistry,
    MimeTranscoder, TranscodeBudget, cf_html_to_utf8_html, dib_to_png, parse_html_fragment_header,
    png_to_dib, utf8_html_to_cf_html, utf8_lf_to_utf16le_crlf, utf16le_crlf_to_utf8_lf,
};
use std::io::{Cursor, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static CPU_BENCH_LOCK: Mutex<()> = Mutex::new(());

struct UppercaseCustomCodec;

impl MimeTranscoder for UppercaseCustomCodec {
    fn codec_name(&self) -> &'static str {
        "custom-upper"
    }

    fn source_mime(&self) -> &str {
        "application/x-hextk-upper"
    }

    fn target_mime(&self) -> &str {
        MIME_TEXT_PLAIN_UTF8
    }

    fn transcode(
        &self,
        input: &mut dyn Read,
        output: &mut dyn Write,
        budget: TranscodeBudget,
    ) -> ToolkitResult<u64> {
        let mut buf = Vec::new();
        input.read_to_end(&mut buf).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("read: {e}"))
        })?;
        if buf.len() > budget.max_input_bytes {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::Overflow, "overflow"));
        }
        let upper = String::from_utf8(buf)
            .map_err(|_| ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidText, "utf8"))?
            .to_uppercase();
        output.write_all(upper.as_bytes()).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("write: {e}"))
        })?;
        Ok(upper.len() as u64)
    }
}

fn build_dib_v5(width: u32, height: i32, bgra_rows: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(124 + bgra_rows.len());
    let mut hdr = [0u8; 124];
    hdr[0..4].copy_from_slice(&124u32.to_le_bytes());
    hdr[4..8].copy_from_slice(&(width as i32).to_le_bytes());
    hdr[8..12].copy_from_slice(&height.to_le_bytes());
    hdr[12..14].copy_from_slice(&1u16.to_le_bytes());
    hdr[14..16].copy_from_slice(&32u16.to_le_bytes());
    hdr[16..20].copy_from_slice(&3u32.to_le_bytes());
    hdr[20..24].copy_from_slice(&(bgra_rows.len() as u32).to_le_bytes());
    hdr[40..44].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
    hdr[44..48].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
    hdr[48..52].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
    hdr[52..56].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
    hdr[56..60].copy_from_slice(&0x7352_4742u32.to_le_bytes());
    out.extend_from_slice(&hdr);
    out.extend_from_slice(bgra_rows);
    out
}

fn build_dib_info40(width: i32, height: i32, bpp: u16, compression: u32, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(40 + body.len());
    let mut hdr = [0u8; 40];
    hdr[0..4].copy_from_slice(&40u32.to_le_bytes());
    hdr[4..8].copy_from_slice(&width.to_le_bytes());
    hdr[8..12].copy_from_slice(&height.to_le_bytes());
    hdr[12..14].copy_from_slice(&1u16.to_le_bytes());
    hdr[14..16].copy_from_slice(&bpp.to_le_bytes());
    hdr[16..20].copy_from_slice(&compression.to_le_bytes());
    hdr[20..24].copy_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(&hdr);
    out.extend_from_slice(body);
    out
}

#[test]
fn passthrough_utf16_emoji_surrogates_and_custom_transcoder_registration() {
    let mut registry = MimeRegistry::with_defaults();

    // Native pass-through for URI-list and UTF-8.
    let uris = b"file:///home/user/demo.iso\r\nfile:///tmp/notes.txt\r\n";
    let passthrough = registry
        .transcode_bytes(MIME_TEXT_URI_LIST, MIME_TEXT_URI_LIST, uris)
        .expect("uri-list passthrough");
    assert_eq!(passthrough, uris);

    // UTF-8 LF <-> UTF-16LE CRLF round-trip including non-BMP emoji & CJK surrogate pairs.
    let sample = "Line 1: 🚀\nLine 2: 👨‍👩‍👧‍👦 𠮷 𝄞\nOlá HexTk!";
    let utf16 = registry
        .transcode_bytes(MIME_TEXT_PLAIN_UTF8, MIME_TEXT_UTF16_LE, sample.as_bytes())
        .expect("utf8 -> utf16le");
    assert!(utf16.ends_with(&[0, 0]), "trailing NUL terminator included");

    // Prepend BOM to verify BOM stripping + CRLF -> LF normalization.
    let mut with_bom = vec![0xFFu8, 0xFEu8];
    with_bom.extend_from_slice(&utf16);
    let back = registry
        .transcode_bytes(MIME_TEXT_UTF16_LE, MIME_UTF8_STRING, &with_bom)
        .expect("utf16le -> UTF8_STRING");
    assert_eq!(std::str::from_utf8(&back).unwrap(), sample);

    // Unpaired lone high surrogate yields U+FFFD without panicking; odd byte count errors cleanly.
    let lone_surrogate = [0x00u8, 0xD8u8, b'A', 0x00u8];
    let decoded = utf16le_crlf_to_utf8_lf(&lone_surrogate, 1024).expect("lone surrogate replaced");
    assert_eq!(std::str::from_utf8(&decoded).unwrap(), "\u{FFFD}A");
    let odd_err = utf16le_crlf_to_utf8_lf(&[0x41, 0x00, 0x42], 1024).unwrap_err();
    assert_eq!(odd_err.kind(), ErrorKind::InvalidText);

    // Verify canonical negotiation for non-XDG peer MIMEs.
    let negotiated = registry.negotiate_host_mimes(&[
        MIME_TEXT_UTF16_LE.into(),
        MIME_HTML_FRAGMENT.into(),
        MIME_IMAGE_DIB.into(),
    ]);
    assert!(negotiated.contains(&MIME_TEXT_PLAIN_UTF8.to_owned()));
    assert!(negotiated.contains(&MIME_UTF8_STRING.to_owned()));
    assert!(negotiated.contains(&MIME_TEXT_HTML.to_owned()));
    assert!(negotiated.contains(&MIME_IMAGE_PNG.to_owned()));

    // Plug in custom transcoder and verify lazy stream wrapping.
    registry.register(Arc::new(UppercaseCustomCodec));
    let lazy_open = registry.wrap_lazy_stream(
        vec!["application/x-hextk-upper".into()],
        Arc::new(|_mime| Ok(Box::new(Cursor::new(b"hello hextk".to_vec())))),
    );
    let mut reader = (lazy_open)(MIME_TEXT_PLAIN_UTF8).expect("lazy open");
    let mut out = String::new();
    reader.read_to_string(&mut out).expect("read");
    assert_eq!(out, "HELLO HEXTK");
}

#[test]
fn html_fragment_roundtrip_multibyte_offsets_and_malformed_header_rejection() {
    let html = "<p>HexTk <b>🚀 café 漢字</b> &amp; clipboard</p>";
    let encoded = utf8_html_to_cf_html(html.as_bytes(), Some("https://hextk.dev/docs"), 65_536)
        .expect("encode cf-html");
    let header = parse_html_fragment_header(&encoded).expect("parse header");
    assert_eq!(header.version, "0.9");
    assert_eq!(header.source_url.as_deref(), Some("https://hextk.dev/docs"));
    assert_eq!(header.end_html, Some(encoded.len()));
    assert_eq!(
        header.end_fragment.unwrap() - header.start_fragment.unwrap(),
        html.len()
    );

    let decoded = cf_html_to_utf8_html(&encoded, 65_536).expect("decode cf-html");
    assert_eq!(std::str::from_utf8(&decoded).unwrap(), html);

    // Also test via MimeRegistry stream interface.
    let reg = MimeRegistry::with_defaults();
    let reg_cf = reg
        .transcode_bytes(MIME_TEXT_HTML, MIME_HTML_FRAGMENT, html.as_bytes())
        .expect("registry html -> cf-html");
    let reg_back = reg
        .transcode_bytes(MIME_HTML_FRAGMENT, MIME_TEXT_HTML, &reg_cf)
        .expect("registry cf-html -> html");
    assert_eq!(reg_back, html.as_bytes());

    // Fallback to comment markers when StartFragment/EndFragment are -1.
    let marker_only = b"Version:0.9\r\nStartHTML:-1\r\nEndHTML:-1\r\nStartFragment:-1\r\nEndFragment:-1\r\n<html><body><!--StartFragment--><i>hi</i><!--EndFragment--></body></html>";
    assert_eq!(cf_html_to_utf8_html(marker_only, 4096).unwrap(), b"<i>hi</i>");

    // Malformed / adversarial offsets must return InvalidArgument without panicking.
    let bad_cases: &[&[u8]] = &[
        b"Version:0.9\r\nStartFragment:500\r\nEndFragment:900\r\n<p>short</p>",
        b"Version:0.9\r\nStartFragment:80\r\nEndFragment:40\r\n<p>swapped</p>",
        b"Version:0.9\r\nStartFragment:999999999999999999999999999\r\nEndFragment:10\r\n",
        b"Version:0.9\r\nStartHTML:100\r\nEndHTML:120\r\nStartFragment:90\r\nEndFragment:110\r\n",
        b"Version:0.9\r\nStartFragment:abc\r\nEndFragment:20\r\n",
        b"not a clipboard html header at all",
    ];
    for case in bad_cases {
        assert!(cf_html_to_utf8_html(case, 4096).is_err(), "expected error for {case:?}");
    }
}

#[test]
fn bitmap_dib_and_bmp_roundtrip_alpha_24bit_bitfields_and_malformed_headers() {
    let reg = MimeRegistry::with_defaults();
    let budget = TranscodeBudget::default();

    // 1. 2x2 top-down 32-bit BGRA BITMAPV5 with distinct per-pixel alpha.
    let top_down_bgra: [u8; 16] = [
        10, 20, 30, 0,     // (0,0) rgba(30,20,10,0)
        40, 50, 60, 128,   // (1,0) rgba(60,50,40,128)
        70, 80, 90, 200,   // (0,1) rgba(90,80,70,200)
        100, 110, 120, 255, // (1,1) rgba(120,110,100,255)
    ];
    let dib_top = build_dib_v5(2, -2, &top_down_bgra);
    let png = reg
        .transcode_bytes(MIME_IMAGE_DIB, MIME_IMAGE_PNG, &dib_top)
        .expect("dib -> png");
    let decoded = decode_png_rgba(&png, PngDecodeOptions::pixbuf()).expect("decode png");
    assert_eq!(
        decoded.pixels(),
        &[
            RgbaPixel::new(30, 20, 10, 0),
            RgbaPixel::new(60, 50, 40, 128),
            RgbaPixel::new(90, 80, 70, 200),
            RgbaPixel::new(120, 110, 100, 255),
        ]
    );

    // Round-trip PNG -> BMP -> PNG preserves exact RGBA pixels including alpha.
    let bmp = reg
        .transcode_bytes(MIME_IMAGE_PNG, MIME_IMAGE_BMP, &png)
        .expect("png -> bmp");
    assert_eq!(&bmp[0..2], b"BM");
    let png_back = reg
        .transcode_bytes(MIME_IMAGE_BMP, MIME_IMAGE_PNG, &bmp)
        .expect("bmp -> png");
    let decoded_back = decode_png_rgba(&png_back, PngDecodeOptions::pixbuf()).expect("decode back");
    assert_eq!(decoded_back.pixels(), decoded.pixels());

    // 2. 24-bit BGR with odd width (3x1 = 9 bytes + 3 padding bytes = 12-byte stride).
    let bgr24_row: [u8; 12] = [
        1, 2, 3,    // pixel 0 -> rgb(3,2,1)
        4, 5, 6,    // pixel 1 -> rgb(6,5,4)
        7, 8, 9,    // pixel 2 -> rgb(9,8,7)
        0xDE, 0xAD, 0xBE, // 3-byte row padding
    ];
    let dib24 = build_dib_info40(3, 1, 24, 0, &bgr24_row);
    let png24 = dib_to_png(&dib24, budget).expect("24-bit dib -> png");
    let dec24 = decode_png_rgba(&png24, PngDecodeOptions::pixbuf()).expect("decode 24-bit");
    assert_eq!(
        dec24.pixels(),
        &[
            RgbaPixel::new(3, 2, 1, 255),
            RgbaPixel::new(6, 5, 4, 255),
            RgbaPixel::new(9, 8, 7, 255),
        ]
    );

    // 3. 32-bit BI_RGB with all-zero alpha promotes to opaque (alpha = 255).
    let rgbx32 = build_dib_info40(1, 1, 32, 0, &[10, 20, 30, 0]);
    let png_rgbx = dib_to_png(&rgbx32, budget).expect("rgbx -> png");
    let dec_rgbx = decode_png_rgba(&png_rgbx, PngDecodeOptions::pixbuf()).expect("decode rgbx");
    assert_eq!(dec_rgbx.pixels(), &[RgbaPixel::new(30, 20, 10, 255)]);

    // 4. Malformed bitmap headers must fail cleanly with ToolkitError.
    let malformed: Vec<Vec<u8>> = vec![
        vec![],
        vec![40, 0, 0, 0],
        build_dib_info40(0, 10, 32, 0, &[]),
        build_dib_info40(-5, 10, 32, 0, &[]),
        build_dib_info40(10, 0, 32, 0, &[]),
        build_dib_info40(10, i32::MIN, 32, 0, &[]),
        build_dib_info40(50_000, 50_000, 32, 0, &[]),
        build_dib_info40(4, 4, 8, 0, &[0; 64]),
        build_dib_info40(4, 4, 32, 99, &[0; 64]),
        build_dib_info40(4, 4, 32, 0, &[0; 12]), // truncated pixels
    ];
    for bad in &malformed {
        assert!(dib_to_png(bad, budget).is_err(), "expected error for len={}", bad.len());
    }
}

#[test]
fn deterministic_fuzz_malformed_bitmaps_html_and_utf16_zero_panics() {
    let _guard = CPU_BENCH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut seed = 0x5EED_CAFE_1234_5678u64;
    let mut next_u64 = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };

    let tight_budget = TranscodeBudget {
        max_input_bytes: 64 * 1024,
        max_output_bytes: 256 * 1024,
    };

    let seed_dib = build_dib_v5(2, 2, &[1, 2, 3, 255, 4, 5, 6, 128, 7, 8, 9, 64, 10, 11, 12, 0]);
    let seed_png = dib_to_png(&seed_dib, tight_budget).expect("seed png");
    let seed_html = utf8_html_to_cf_html(b"<b>fuzz</b>", None, 4096).expect("seed html");
    let seed_u16 = utf8_lf_to_utf16le_crlf("🚀\nhello".as_bytes(), true, 4096).expect("seed u16");

    for iter in 0..750u32 {
        let mut dib_mut = seed_dib.clone();
        let mut png_mut = seed_png.clone();
        let mut html_mut = seed_html.clone();
        let mut u16_mut = seed_u16.clone();

        for target in [&mut dib_mut, &mut png_mut, &mut html_mut, &mut u16_mut] {
            let flips = (next_u64() % 6) + 1;
            for _ in 0..flips {
                if !target.is_empty() {
                    let idx = (next_u64() as usize) % target.len();
                    target[idx] = (next_u64() & 0xFF) as u8;
                }
            }
            if iter % 5 == 0 && target.len() > 2 {
                let new_len = (next_u64() as usize) % target.len();
                target.truncate(new_len);
            }
        }

        let _ = dib_to_png(&dib_mut, tight_budget);
        let _ = png_to_dib(&png_mut, iter % 2 == 0, tight_budget);
        let _ = cf_html_to_utf8_html(&html_mut, tight_budget.max_output_bytes);
        let _ = utf16le_crlf_to_utf8_lf(&u16_mut, tight_budget.max_output_bytes);
    }
}

#[test]
fn four_k_rgba_screenshot_dib_png_roundtrip_under_35ms_and_zero_temp_files() {
    let _guard = CPU_BENCH_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let width = 3840u32;
    let height = 2160u32;
    let pixel_bytes = (width as usize) * (height as usize) * 4;
    let mut bgra = vec![0u8; pixel_bytes];
    for (idx, px) in bgra.chunks_exact_mut(4).enumerate() {
        px[0] = (idx & 0xFF) as u8;
        px[1] = ((idx >> 8) & 0xFF) as u8;
        px[2] = ((idx >> 16) & 0xFF) as u8;
        px[3] = if idx % 17 == 0 { 128 } else { 255 };
    }
    let dib = build_dib_v5(width, height as i32, &bgra);
    let budget = TranscodeBudget::default();

    let tmp_before: usize = std::fs::read_dir(std::env::temp_dir())
        .map(|rd| rd.count())
        .unwrap_or(0);

    // Warm allocator pages once so first-touch kernel mmap faults do not skew steady-state timing.
    let _warm = dib_to_png(&dib, budget).expect("4K warmup");
    drop(_warm);

    let t_enc = Instant::now();
    let png = dib_to_png(&dib, budget).expect("4K dib -> png");
    let enc_elapsed = t_enc.elapsed();

    let t_dec = Instant::now();
    let dib_roundtrip = png_to_dib(&png, false, budget).expect("4K png -> dib");
    let dec_elapsed = t_dec.elapsed();

    let tmp_after: usize = std::fs::read_dir(std::env::temp_dir())
        .map(|rd| rd.count())
        .unwrap_or(0);

    assert_eq!(dib_roundtrip.len(), dib.len());
    assert_eq!(dib_roundtrip[124..], dib[124..], "4K RGBA round-trip must be bit-exact");
    assert_eq!(tmp_before, tmp_after, "transcoder must create 0 temp files");

    eprintln!(
        "VM04 4K (3840x2160) RGBA8: dib->png = {:.2} ms, png->dib = {:.2} ms",
        enc_elapsed.as_secs_f64() * 1000.0,
        dec_elapsed.as_secs_f64() * 1000.0
    );

    #[cfg(not(debug_assertions))]
    {
        assert!(
            enc_elapsed < Duration::from_millis(35),
            "4K dib->png took {enc_elapsed:?}, expected < 35 ms"
        );
        assert!(
            dec_elapsed < Duration::from_millis(35),
            "4K png->dib took {dec_elapsed:?}, expected < 35 ms"
        );
    }
    #[cfg(debug_assertions)]
    {
        let _ = Duration::from_millis(35);
    }
}
