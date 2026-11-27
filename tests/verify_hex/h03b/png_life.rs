//! Module: hex_toolkit.tests.verify_hex.h03b.png_life
//! Purpose: Prove PNG encoder and decoder lifecycles and boundaries: predictor reconstruction
//! per layout, chunk-split streams, mixed DEFLATE blocks, refusals and owned results.
//! Created: 2026-11-25
//! Architecture: A tiny reference encoder in this file writes stored and fixed-Huffman DEFLATE
//! and applies the five PNG predictors, so every expected pixel is computed independently of
//! the crate. Round-one fixtures cover dynamic Huffman and palette files.

use crate::hex_h03_png::{BAD_ADLER, GRAY_UNTAGGED, PALETTE_ALPHA, RGBA_DYNAMIC};
use crate::hex_h03b_support::{png_chunks, png_file};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::png::{
    PngDecodeError, PngDecodeOptions, PngEncodeError, PngEncodeOptions, decode_png_rgba,
    encode_png_rgba,
};
use hex_toolkit::surface::RgbaPixel;

const ADLER_MODULUS: u32 = 65_521;
const STORED_MAX: usize = u16::MAX as usize;
const GRAY: u8 = 0;
const RGB: u8 = 2;
const INDEXED: u8 = 3;
const GRAY_ALPHA: u8 = 4;
const RGBA: u8 = 6;
const FILTERS: u8 = 5;
const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

fn adler32(bytes: &[u8]) -> u32 {
    let (mut low, mut high) = (1u32, 0u32);
    for byte in bytes {
        low = (low + u32::from(*byte)) % ADLER_MODULUS;
        high = (high + low) % ADLER_MODULUS;
    }
    (high << 16) | low
}

/// zlib stream of stored blocks only.
fn stored_zlib(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = if data.is_empty() {
        vec![&[]]
    } else {
        data.chunks(STORED_MAX).collect()
    };
    for (index, block) in blocks.iter().enumerate() {
        out.push(u8::from(index + 1 == blocks.len()));
        let length = block.len() as u16;
        out.extend(length.to_le_bytes());
        out.extend((!length).to_le_bytes());
        out.extend(*block);
    }
    out.extend(adler32(data).to_be_bytes());
    out
}

/// LSB-first DEFLATE bit writer; Huffman codes go most significant bit first.
#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    current: u32,
    used: u32,
}

impl BitWriter {
    fn put(&mut self, value: u32, count: u32) {
        for bit in 0..count {
            self.current |= ((value >> bit) & 1) << self.used;
            self.used += 1;
            if self.used == u8::BITS {
                self.bytes.push(self.current as u8);
                self.current = 0;
                self.used = 0;
            }
        }
    }

    fn code(&mut self, code: u32, length: u32) {
        for bit in (0..length).rev() {
            self.put((code >> bit) & 1, 1);
        }
    }

    fn align(&mut self) {
        if self.used != 0 {
            self.bytes.push(self.current as u8);
            self.current = 0;
            self.used = 0;
        }
    }

    fn fixed_symbol(&mut self, symbol: u32) {
        match symbol {
            0..=143 => self.code(0x30 + symbol, 8),
            144..=255 => self.code(0x190 + symbol - 144, 9),
            256..=279 => self.code(symbol - 256, 7),
            _ => self.code(0xc0 + symbol - 280, 8),
        }
    }
}

/// Pieces of one fixed-Huffman block.
enum Piece {
    Literal(u8),
    /// Copy of 3..=10 bytes at distance 1 or 2.
    Copy {
        length: u32,
        distance: u32,
    },
}

/// zlib stream: one non-final fixed block of pieces, then a final stored block.
fn mixed_zlib(pieces: &[Piece], stored: &[u8], expanded: &[u8]) -> Vec<u8> {
    let mut bits = BitWriter::default();
    bits.put(0, 1);
    bits.put(1, 2);
    for piece in pieces {
        match piece {
            Piece::Literal(value) => bits.fixed_symbol(u32::from(*value)),
            Piece::Copy { length, distance } => {
                bits.fixed_symbol(254 + length);
                bits.code(distance - 1, 5);
            }
        }
    }
    bits.fixed_symbol(256);
    bits.put(1, 1);
    bits.put(0, 2);
    bits.align();
    bits.put(stored.len() as u32, 16);
    bits.put(!(stored.len() as u32) & 0xffff, 16);
    for byte in stored {
        bits.put(u32::from(*byte), 8);
    }
    let mut out = vec![0x78, 0x01];
    out.extend(bits.bytes);
    out.extend(adler32(expanded).to_be_bytes());
    out
}

fn header(width: u32, height: u32, depth: u8, color: u8, interlace: u8) -> Vec<u8> {
    let mut data = width.to_be_bytes().to_vec();
    data.extend(height.to_be_bytes());
    data.extend([depth, color, 0, 0, interlace]);
    data
}

/// sRGB-tagged PNG with the given IHDR, optional pre-IDAT chunks and IDAT pieces.
fn png(ihdr: Vec<u8>, extra: Vec<([u8; 4], Vec<u8>)>, idat: Vec<Vec<u8>>) -> Vec<u8> {
    let mut chunks = vec![(*b"IHDR", ihdr), (*b"sRGB", vec![0])];
    chunks.extend(extra);
    chunks.extend(idat.into_iter().map(|data| (*b"IDAT", data)));
    chunks.push((*b"IEND", Vec::new()));
    png_file(&chunks)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = (
        (p - i16::from(a)).abs(),
        (p - i16::from(b)).abs(),
        (p - i16::from(c)).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Applies one predictor per row (filter type, raw row bytes) with the given byte stride.
fn filter_rows(rows: &[Vec<u8>], types: &[u8], stride: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let kind = types[index % types.len()];
        out.push(kind);
        let prior = index.checked_sub(1).map(|previous| &rows[previous]);
        for (column, &value) in row.iter().enumerate() {
            let a = column.checked_sub(stride).map_or(0, |left| row[left]);
            let b = prior.map_or(0, |prior| prior[column]);
            let c = match (column.checked_sub(stride), prior) {
                (Some(left), Some(prior)) => prior[left],
                _ => 0,
            };
            let predicted = match kind {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                _ => paeth(a, b, c),
            };
            out.push(value.wrapping_sub(predicted));
        }
    }
    out
}

/// One test layout: color type, depth, channels, and the raw row bytes plus expected pixels.
struct Layout {
    color: u8,
    depth: u8,
    width: usize,
    height: usize,
}

impl Layout {
    fn channels(&self) -> usize {
        match self.color {
            GRAY | INDEXED => 1,
            GRAY_ALPHA => 2,
            RGB => 3,
            _ => 4,
        }
    }

    fn stride(&self) -> usize {
        (self.channels() * usize::from(self.depth)).div_ceil(8)
    }

    fn sample(x: usize, y: usize, channel: usize) -> u8 {
        ((x * 37 + y * 91 + channel * 53 + 13) % 256) as u8
    }

    /// Raw rows and expected RGBA pixels for this layout.
    fn image(&self) -> (Vec<Vec<u8>>, Vec<RgbaPixel>) {
        let mut rows = Vec::new();
        let mut pixels = Vec::new();
        for y in 0..self.height {
            let mut row = Vec::new();
            let mut packed = 0u8;
            let mut filled = 0;
            for x in 0..self.width {
                let samples: Vec<u8> = (0..self.channels())
                    .map(|channel| Self::sample(x, y, channel))
                    .collect();
                match self.depth {
                    16 => samples
                        .iter()
                        .for_each(|value| row.extend([*value, *value])),
                    8 => row.extend(&samples),
                    _ => {
                        let value = samples[0] >> (8 - self.depth);
                        packed |= value << (8 - u32::from(self.depth) - filled);
                        filled += u32::from(self.depth);
                        if filled == 8 {
                            row.push(packed);
                            packed = 0;
                            filled = 0;
                        }
                    }
                }
                let scaled: Vec<u8> = if self.depth < 8 {
                    let maximum = (1u32 << self.depth) - 1;
                    let value = u32::from(samples[0] >> (8 - self.depth));
                    vec![((value * 255 + maximum / 2) / maximum) as u8]
                } else {
                    samples
                };
                pixels.push(match self.color {
                    GRAY => RgbaPixel::new(scaled[0], scaled[0], scaled[0], 255),
                    GRAY_ALPHA => RgbaPixel::new(scaled[0], scaled[0], scaled[0], scaled[1]),
                    RGB => RgbaPixel::new(scaled[0], scaled[1], scaled[2], 255),
                    _ => RgbaPixel::new(scaled[0], scaled[1], scaled[2], scaled[3]),
                });
            }
            if filled != 0 {
                row.push(packed);
            }
            rows.push(row);
        }
        (rows, pixels)
    }

    fn file(&self, rows: &[Vec<u8>], types: &[u8]) -> Vec<u8> {
        let filtered = filter_rows(rows, types, self.stride());
        png(
            header(
                self.width as u32,
                self.height as u32,
                self.depth,
                self.color,
                0,
            ),
            Vec::new(),
            vec![stored_zlib(&filtered)],
        )
    }
}

fn layouts() -> Vec<Layout> {
    let sized = |color, depth| Layout {
        color,
        depth,
        width: 5,
        height: 5,
    };
    vec![
        sized(GRAY, 8),
        sized(GRAY_ALPHA, 8),
        sized(RGB, 8),
        sized(RGBA, 8),
        sized(RGBA, 16),
        sized(GRAY_ALPHA, 16),
        sized(GRAY, 2),
        sized(GRAY, 1),
    ]
}

fn options() -> PngDecodeOptions {
    PngDecodeOptions::default()
}

#[test]
fn every_predictor_reconstructs_each_layout_and_decoders_keep_no_state() {
    let mut mismatches = Vec::new();
    for layout in layouts() {
        let (rows, expected) = layout.image();
        let mut files: Vec<(String, Vec<u8>)> = (0..FILTERS)
            .map(|kind| (format!("filter {kind}"), layout.file(&rows, &[kind])))
            .collect();
        files.push(("cycled".into(), layout.file(&rows, &[4, 3, 2, 1, 0])));
        for (name, file) in &files {
            let label = format!("color {} depth {} {name}", layout.color, layout.depth);
            match decode_png_rgba(file, options()) {
                Ok(first) => {
                    let second = decode_png_rgba(file, options()).unwrap();
                    if first.pixels() != expected.as_slice() {
                        mismatches.push(format!("{label}: pixels differ"));
                    }
                    if second.pixels() != first.pixels() {
                        mismatches.push(format!("{label}: repeat decode differs"));
                    }
                    if first.palette().is_some() || first.profile() != RgbProfile::Srgb {
                        mismatches.push(format!("{label}: metadata"));
                    }
                }
                Err(error) => mismatches.push(format!("{label}: {error:?}")),
            }
        }
        let mut bad = layout.file(&rows, &[0]);
        let mut chunks = png_chunks(&bad);
        let idat = chunks.iter_mut().find(|(kind, _)| kind == b"IDAT").unwrap();
        let mut filtered = filter_rows(&rows, &[0], layout.stride());
        filtered[0] = FILTERS;
        idat.1 = stored_zlib(&filtered);
        bad = png_file(&chunks);
        if !matches!(
            decode_png_rgba(&bad, options()),
            Err(PngDecodeError::InvalidFilter)
        ) {
            mismatches.push(format!(
                "color {} depth {}: filter 5",
                layout.color, layout.depth
            ));
        }
        let after = decode_png_rgba(&files[0].1, options()).unwrap();
        if after.pixels() != expected.as_slice() {
            mismatches.push("a refused filter changed a later decode".into());
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

#[test]
fn unsupported_headers_refuse_before_inflation_and_valid_ones_still_decode() {
    let idat = vec![stored_zlib(&[0, 0])];
    for (color, depth, error) in [
        (1, 8, "color type 1"),
        (5, 8, "color type 5"),
        (7, 8, "color type 7"),
        (RGB, 4, "rgb depth 4"),
        (RGBA, 1, "rgba depth 1"),
        (GRAY_ALPHA, 2, "gray-alpha depth 2"),
        (INDEXED, 16, "indexed depth 16"),
        (GRAY, 3, "gray depth 3"),
    ] {
        let file = png(header(1, 1, depth, color, 0), Vec::new(), idat.clone());
        assert!(
            matches!(
                decode_png_rgba(&file, options()),
                Err(PngDecodeError::UnsupportedFormat)
            ),
            "{error}"
        );
    }
    let interlace = png(header(1, 1, 8, GRAY, 2), Vec::new(), idat.clone());
    assert!(matches!(
        decode_png_rgba(&interlace, options()),
        Err(PngDecodeError::UnsupportedFormat)
    ));
    for (width, height) in [(0, 1), (1, 0), (0x8000_0000, 1), (16_385, 1)] {
        let file = png(header(width, height, 8, GRAY, 0), Vec::new(), idat.clone());
        assert!(
            matches!(
                decode_png_rgba(&file, options()),
                Err(PngDecodeError::InvalidDimensions)
            ),
            "{width}x{height}"
        );
    }
    let wide = png(header(16_384, 16_384, 8, RGBA, 0), Vec::new(), idat.clone());
    assert!(
        matches!(
            decode_png_rgba(&wide, options()),
            Err(PngDecodeError::ByteLimit)
        ),
        "the expanded size is checked before allocation"
    );
    let valid = png(
        header(1, 1, 8, GRAY, 0),
        Vec::new(),
        vec![stored_zlib(&[0, 0x2a])],
    );
    assert_eq!(
        decode_png_rgba(&valid, options()).unwrap().pixels(),
        &[RgbaPixel::new(0x2a, 0x2a, 0x2a, 255)]
    );
}

#[test]
fn adam7_passes_expand_into_the_full_image_like_noninterlaced_rows() {
    let layout = Layout {
        color: RGB,
        depth: 8,
        width: 9,
        height: 10,
    };
    let (rows, expected) = layout.image();
    let channels = layout.channels();
    let mut filtered = Vec::new();
    for (x0, y0, dx, dy) in ADAM7 {
        let pass: Vec<Vec<u8>> = (y0..layout.height)
            .step_by(dy)
            .map(|y| {
                (x0..layout.width)
                    .step_by(dx)
                    .flat_map(|x| rows[y][x * channels..(x + 1) * channels].to_vec())
                    .collect::<Vec<u8>>()
            })
            .filter(|row| !row.is_empty())
            .collect();
        filtered.extend(filter_rows(&pass, &[4, 1], layout.stride()));
    }
    let file = png(
        header(9, 10, 8, RGB, 1),
        Vec::new(),
        vec![stored_zlib(&filtered)],
    );
    let decoded = decode_png_rgba(&file, options()).unwrap();
    assert_eq!(decoded.pixels(), expected.as_slice());
    let plain = decode_png_rgba(&layout.file(&rows, &[0]), options()).unwrap();
    assert_eq!(
        decoded.pixels(),
        plain.pixels(),
        "interlacing changes no pixel"
    );
    let mut short = filtered.clone();
    short.pop();
    let truncated = png(
        header(9, 10, 8, RGB, 1),
        Vec::new(),
        vec![stored_zlib(&short)],
    );
    assert!(
        decode_png_rgba(&truncated, options()).is_err(),
        "a short pass is refused"
    );
}

#[test]
fn idat_streams_cross_empty_and_single_byte_chunks_with_identical_output() {
    let reference = decode_png_rgba(RGBA_DYNAMIC, options()).unwrap();
    let chunks = png_chunks(RGBA_DYNAMIC);
    let stream: Vec<u8> = chunks
        .iter()
        .filter(|(kind, _)| kind == b"IDAT")
        .flat_map(|(_, data)| data.clone())
        .collect();
    let mut split: Vec<([u8; 4], Vec<u8>)> = chunks
        .iter()
        .filter(|(kind, _)| kind != b"IDAT" && kind != b"IEND")
        .cloned()
        .collect();
    split.push((*b"IDAT", Vec::new()));
    for byte in &stream {
        split.push((*b"IDAT", vec![*byte]));
        split.push((*b"IDAT", Vec::new()));
    }
    split.push((*b"IEND", Vec::new()));
    let file = png_file(&split);
    let decoded = decode_png_rgba(&file, options()).unwrap();
    assert_eq!(
        decoded.pixels(),
        reference.pixels(),
        "dynamic codes cross every split"
    );
    drop(file);
    assert_eq!(decoded.dimensions(), reference.dimensions());

    let mut interrupted = split.clone();
    let middle = interrupted.len() / 2;
    interrupted.insert(middle, (*b"tEXt", b"k\0v".to_vec()));
    assert!(matches!(
        decode_png_rgba(&png_file(&interrupted), options()),
        Err(PngDecodeError::InvalidOrder)
    ));
    let mut no_idat: Vec<([u8; 4], Vec<u8>)> = chunks
        .iter()
        .filter(|(kind, _)| kind != b"IDAT")
        .cloned()
        .collect();
    assert!(matches!(
        decode_png_rgba(&png_file(&no_idat), options()),
        Err(PngDecodeError::InvalidOrder)
    ));
    no_idat.push((*b"IEND", Vec::new()));
    assert!(matches!(
        decode_png_rgba(&png_file(&no_idat), options()),
        Err(PngDecodeError::InvalidOrder)
    ));
    let mut tail = chunks.clone();
    let last_idat = tail.iter().rposition(|(kind, _)| kind == b"IDAT").unwrap();
    tail[last_idat].1.extend([1, 2, 3]);
    assert_eq!(
        decode_png_rgba(&png_file(&tail), options())
            .unwrap()
            .pixels(),
        reference.pixels(),
        "unused bytes after the zlib checksum are consumed without effect"
    );
    let mut ancillary = chunks.clone();
    ancillary.insert(1, (*b"zzZz", vec![9; 4]));
    assert_eq!(
        decode_png_rgba(&png_file(&ancillary), options())
            .unwrap()
            .pixels(),
        reference.pixels(),
        "unknown ancillary chunks are skipped"
    );
    let mut critical = chunks;
    critical.insert(1, (*b"ZZZZ", vec![9; 4]));
    assert!(matches!(
        decode_png_rgba(&png_file(&critical), options()),
        Err(PngDecodeError::UnsupportedChunk(kind)) if kind == *b"ZZZZ"
    ));
}

#[test]
fn mixed_fixed_and_stored_blocks_align_and_overlapping_copies_expand() {
    let mut expanded = vec![0, 0x41];
    expanded.extend([0x41; 10]);
    expanded.push(0x42);
    let pieces = [
        Piece::Literal(0),
        Piece::Literal(0x41),
        Piece::Copy {
            length: 10,
            distance: 1,
        },
    ];
    let stream = mixed_zlib(&pieces, &[0x42], &expanded);
    let file = png(header(12, 1, 8, GRAY, 0), Vec::new(), vec![stream.clone()]);
    let mut want = vec![RgbaPixel::new(0x41, 0x41, 0x41, 255); 11];
    want.push(RgbaPixel::new(0x42, 0x42, 0x42, 255));
    assert_eq!(
        decode_png_rgba(&file, options()).unwrap().pixels(),
        want.as_slice()
    );
    let bytewise = png(
        header(12, 1, 8, GRAY, 0),
        Vec::new(),
        stream.iter().map(|byte| vec![*byte]).collect(),
    );
    assert_eq!(
        decode_png_rgba(&bytewise, options()).unwrap().pixels(),
        want.as_slice(),
        "block alignment holds across one-byte chunks"
    );

    let two_back = [
        Piece::Literal(0),
        Piece::Literal(7),
        Piece::Literal(9),
        Piece::Copy {
            length: 9,
            distance: 2,
        },
    ];
    let mut pattern = vec![0, 7, 9];
    for index in 0..9 {
        pattern.push(pattern[1 + index % 2 + (index / 2) * 2]);
    }
    pattern.push(5);
    let file = png(
        header(12, 1, 8, GRAY, 0),
        Vec::new(),
        vec![mixed_zlib(&two_back, &[5], &pattern)],
    );
    let gray: Vec<u8> = decode_png_rgba(&file, options())
        .unwrap()
        .pixels()
        .iter()
        .map(|pixel| pixel.red)
        .collect();
    assert_eq!(gray, pattern[1..].to_vec(), "distance-two copies alternate");

    let early = [
        Piece::Literal(0),
        Piece::Copy {
            length: 3,
            distance: 2,
        },
    ];
    let file = png(
        header(3, 1, 8, GRAY, 0),
        Vec::new(),
        vec![mixed_zlib(&early, &[], &[0; 4])],
    );
    assert!(matches!(
        decode_png_rgba(&file, options()),
        Err(PngDecodeError::InvalidBackReference)
    ));
    let mut wrong = stream.clone();
    let checksum = wrong.len() - 1;
    wrong[checksum] ^= 1;
    let file = png(header(12, 1, 8, GRAY, 0), Vec::new(), vec![wrong]);
    assert!(matches!(
        decode_png_rgba(&file, options()),
        Err(PngDecodeError::InvalidChecksum)
    ));
    let mut long = expanded.clone();
    long.push(0);
    let file = png(
        header(12, 1, 8, GRAY, 0),
        Vec::new(),
        vec![stored_zlib(&long)],
    );
    assert!(
        decode_png_rgba(&file, options()).is_err(),
        "extra expanded bytes are refused"
    );
}

#[test]
fn concurrent_decoders_share_no_mutable_state_and_refusals_do_not_leak() {
    let mut stream = vec![0, 0x41];
    stream.extend([0x41; 10]);
    stream.push(0x42);
    let pieces = [
        Piece::Literal(0),
        Piece::Literal(0x41),
        Piece::Copy {
            length: 10,
            distance: 1,
        },
    ];
    let fixed = png(
        header(12, 1, 8, GRAY, 0),
        Vec::new(),
        vec![mixed_zlib(&pieces, &[0x42], &stream)],
    );
    let dynamic = decode_png_rgba(RGBA_DYNAMIC, options())
        .unwrap()
        .into_pixels();
    let fixed_pixels = decode_png_rgba(&fixed, options()).unwrap().into_pixels();
    let workers: Vec<_> = (0..4)
        .map(|index| {
            let fixed = fixed.clone();
            let (dynamic, fixed_pixels) = (dynamic.clone(), fixed_pixels.clone());
            std::thread::spawn(move || {
                for round in 0..8 {
                    if (index + round) % 3 == 0 {
                        assert!(decode_png_rgba(BAD_ADLER, PngDecodeOptions::default()).is_err());
                    }
                    let got = decode_png_rgba(RGBA_DYNAMIC, PngDecodeOptions::default()).unwrap();
                    assert_eq!(got.pixels(), dynamic.as_slice());
                    let got = decode_png_rgba(&fixed, PngDecodeOptions::default()).unwrap();
                    assert_eq!(got.pixels(), fixed_pixels.as_slice());
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().expect("decoder thread");
    }
}

#[test]
fn profile_fallbacks_apply_per_call_and_never_stick_to_later_decodes() {
    let fallback = PngDecodeOptions {
        unmarked_profile: Some(RgbProfile::DisplayP3),
        ..PngDecodeOptions::default()
    };
    assert_eq!(
        decode_png_rgba(GRAY_UNTAGGED, fallback).unwrap().profile(),
        RgbProfile::DisplayP3
    );
    assert!(
        matches!(
            decode_png_rgba(GRAY_UNTAGGED, options()),
            Err(PngDecodeError::MissingProfile)
        ),
        "an earlier fallback does not stick"
    );
    let tagged = png(
        header(1, 1, 8, GRAY, 0),
        Vec::new(),
        vec![stored_zlib(&[0, 9])],
    );
    assert_eq!(
        decode_png_rgba(&tagged, fallback).unwrap().profile(),
        RgbProfile::Srgb
    );
    for intent in 0..=3u8 {
        let mut chunks = png_chunks(&tagged);
        chunks[1].1 = vec![intent];
        assert_eq!(
            decode_png_rgba(&png_file(&chunks), options())
                .unwrap()
                .profile(),
            RgbProfile::Srgb,
            "rendering intent {intent}"
        );
    }
    let mut chunks = png_chunks(&tagged);
    chunks[1].1 = vec![4];
    assert!(matches!(
        decode_png_rgba(&png_file(&chunks), options()),
        Err(PngDecodeError::InvalidOrder)
    ));
    let mut gamma = png_chunks(&tagged);
    gamma.insert(1, (*b"gAMA", 45_455u32.to_be_bytes().to_vec()));
    let gamma = png_file(&gamma);
    assert!(matches!(
        decode_png_rgba(&gamma, options()),
        Err(PngDecodeError::UnsupportedProfile)
    ));
    assert_eq!(
        decode_png_rgba(&gamma, PngDecodeOptions::pixbuf())
            .unwrap()
            .pixels(),
        &[RgbaPixel::new(9, 9, 9, 255)],
        "the pixbuf policy skips unapplied color chunks"
    );
    assert_eq!(
        decode_png_rgba(&tagged, options()).unwrap().pixels(),
        &[RgbaPixel::new(9, 9, 9, 255)]
    );
    for (max_bytes, max_decoded_bytes) in [(0, 1), (1, 0), (usize::MAX, 1), (1, usize::MAX)] {
        let limits = PngDecodeOptions {
            max_bytes,
            max_decoded_bytes,
            ..options()
        };
        assert!(
            matches!(
                decode_png_rgba(&tagged, limits),
                Err(PngDecodeError::ByteLimit)
            ),
            "{max_bytes} {max_decoded_bytes}"
        );
    }
}

#[test]
fn palettes_and_color_keys_are_owned_results_and_reject_misordered_chunks() {
    let decoded = decode_png_rgba(PALETTE_ALPHA, options()).unwrap();
    let palette = decoded.palette().unwrap().to_vec();
    let again = decode_png_rgba(PALETTE_ALPHA, options()).unwrap();
    assert_eq!(again.palette().unwrap(), palette.as_slice());
    let pixels = decoded.into_pixels();
    assert_eq!(pixels, palette, "pixels index the palette in order");

    let entries = vec![10, 20, 30, 40, 50, 60];
    let indexed = |extra: Vec<([u8; 4], Vec<u8>)>, depth: u8, raw: Vec<u8>| {
        png(
            header(2, 1, depth, INDEXED, 0),
            extra,
            vec![stored_zlib(&raw)],
        )
    };
    let file = indexed(
        vec![(*b"PLTE", entries.clone()), (*b"tRNS", vec![7])],
        8,
        vec![0, 1, 0],
    );
    let decoded = decode_png_rgba(&file, options()).unwrap();
    assert_eq!(
        decoded.pixels(),
        &[
            RgbaPixel::new(40, 50, 60, 255),
            RgbaPixel::new(10, 20, 30, 7)
        ]
    );
    let packed = indexed(vec![(*b"PLTE", entries.clone())], 1, vec![0, 0b0100_0000]);
    assert_eq!(
        decode_png_rgba(&packed, options()).unwrap().pixels(),
        &[
            RgbaPixel::new(10, 20, 30, 255),
            RgbaPixel::new(40, 50, 60, 255)
        ]
    );
    for (extra, name) in [
        (
            vec![(*b"tRNS", vec![7]), (*b"PLTE", entries.clone())],
            "tRNS before PLTE",
        ),
        (
            vec![(*b"PLTE", entries.clone()), (*b"tRNS", vec![1, 2, 3])],
            "too many alphas",
        ),
        (vec![(*b"PLTE", vec![1, 2])], "partial triplet"),
        (vec![(*b"PLTE", vec![0; 9])], "three entries at depth 1"),
        (Vec::new(), "missing palette"),
    ] {
        assert!(
            decode_png_rgba(&indexed(extra, 1, vec![0, 0]), options()).is_err(),
            "{name}"
        );
    }
    let suggested = png(
        header(1, 1, 8, RGB, 0),
        vec![(*b"PLTE", vec![1, 2, 3])],
        vec![stored_zlib(&[0, 4, 5, 6])],
    );
    let decoded = decode_png_rgba(&suggested, options()).unwrap();
    assert_eq!(
        decoded.pixels(),
        &[RgbaPixel::new(4, 5, 6, 255)],
        "a suggested palette is unused"
    );
    assert_eq!(decoded.palette(), Some(&[RgbaPixel::new(1, 2, 3, 255)][..]));
    let keyed16 = png(
        header(2, 1, 16, GRAY, 0),
        vec![(*b"tRNS", vec![0x12, 0x34])],
        vec![stored_zlib(&[0, 0x12, 0x34, 0x13, 0x34])],
    );
    let keyed = decode_png_rgba(&keyed16, options()).unwrap();
    assert_eq!(
        keyed.pixels()[0].alpha,
        0,
        "16-bit keys compare all sixteen bits"
    );
    assert_eq!(keyed.pixels()[1].alpha, 255);
    let late = png_file(&[
        (*b"IHDR", header(1, 1, 8, GRAY, 0)),
        (*b"sRGB", vec![0]),
        (*b"IDAT", stored_zlib(&[0, 1])),
        (*b"tRNS", vec![0, 1]),
        (*b"IEND", Vec::new()),
    ]);
    assert!(matches!(
        decode_png_rgba(&late, options()),
        Err(PngDecodeError::InvalidOrder)
    ));
}

#[test]
fn encoded_pngs_own_their_bytes_and_limits_refuse_without_partial_output() {
    let dimensions = PixelDimensions::new(3, 2).unwrap();
    let mut pixels: Vec<RgbaPixel> = (0..6u8)
        .map(|index| RgbaPixel::new(index, index * 2, index * 3, 255 - index))
        .collect();
    let encoded = encode_png_rgba(
        dimensions,
        &pixels,
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .unwrap();
    let exact = encoded.bytes().len();
    pixels[0] = RgbaPixel::BLACK;
    let decoded = decode_png_rgba(encoded.bytes(), options()).unwrap();
    assert_eq!(
        decoded.pixels()[0],
        RgbaPixel::new(0, 0, 0, 255),
        "encoding copied the input"
    );
    assert_eq!(encoded.dimensions(), dimensions);
    let again = encode_png_rgba(
        dimensions,
        &pixels,
        RgbProfile::Srgb,
        PngEncodeOptions { max_bytes: exact },
    )
    .unwrap();
    assert_eq!(again.bytes().len(), exact, "an exact byte budget is enough");
    assert!(matches!(
        encode_png_rgba(
            dimensions,
            &pixels,
            RgbProfile::Srgb,
            PngEncodeOptions {
                max_bytes: exact - 1
            }
        ),
        Err(PngEncodeError::ByteLimit)
    ));
    assert!(matches!(
        encode_png_rgba(
            dimensions,
            &pixels,
            RgbProfile::Srgb,
            PngEncodeOptions { max_bytes: 0 }
        ),
        Err(PngEncodeError::ByteLimit)
    ));
    assert!(matches!(
        encode_png_rgba(
            dimensions,
            &pixels[..5],
            RgbProfile::Srgb,
            PngEncodeOptions::default()
        ),
        Err(PngEncodeError::PixelCountMismatch)
    ));
    let bytes = again.into_bytes();
    let chunks = png_chunks(&bytes);
    let kinds: Vec<[u8; 4]> = chunks.iter().map(|(kind, _)| *kind).collect();
    assert_eq!(kinds, [*b"IHDR", *b"sRGB", *b"IDAT", *b"IEND"]);
    let reencoded = encode_png_rgba(
        decoded.dimensions(),
        decoded.pixels(),
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .unwrap();
    assert_eq!(
        decode_png_rgba(reencoded.bytes(), options())
            .unwrap()
            .pixels(),
        decoded.pixels(),
        "an sRGB round trip is lossless"
    );
    let one = PixelDimensions::new(1, 1).unwrap();
    let tiny = encode_png_rgba(
        one,
        &[RgbaPixel::TRANSPARENT],
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .unwrap();
    assert_eq!(
        decode_png_rgba(tiny.bytes(), options()).unwrap().pixels(),
        &[RgbaPixel::TRANSPARENT]
    );
    let wide = PixelDimensions::new(16_384, 1).unwrap();
    let row = vec![RgbaPixel::new(1, 2, 3, 4); 16_384];
    let blocks =
        encode_png_rgba(wide, &row, RgbProfile::Srgb, PngEncodeOptions::default()).unwrap();
    assert_eq!(
        decode_png_rgba(blocks.bytes(), options())
            .unwrap()
            .into_pixels(),
        row,
        "a row longer than one stored block splits across blocks"
    );
}

#[test]
fn every_truncation_and_header_flip_of_a_dynamic_stream_refuses_typed() {
    let reference = decode_png_rgba(RGBA_DYNAMIC, options())
        .unwrap()
        .into_pixels();
    let chunks = png_chunks(RGBA_DYNAMIC);
    let stream: Vec<u8> = chunks
        .iter()
        .filter(|(kind, _)| kind == b"IDAT")
        .flat_map(|(_, data)| data.clone())
        .collect();
    let rebuild = |idat: Vec<u8>| {
        let mut rebuilt: Vec<([u8; 4], Vec<u8>)> = chunks
            .iter()
            .filter(|(kind, _)| kind != b"IDAT" && kind != b"IEND")
            .cloned()
            .collect();
        rebuilt.push((*b"IDAT", idat));
        rebuilt.push((*b"IEND", Vec::new()));
        png_file(&rebuilt)
    };
    let mut accepted = Vec::new();
    for length in 0..stream.len() {
        if decode_png_rgba(&rebuild(stream[..length].to_vec()), options()).is_ok() {
            accepted.push(length);
        }
    }
    assert!(
        accepted.is_empty(),
        "truncated streams decoded: {accepted:?}"
    );
    let header_bytes = 40.min(stream.len());
    let mut silent = Vec::new();
    for index in 2..header_bytes {
        for bit in 0..8 {
            let mut flipped = stream.clone();
            flipped[index] ^= 1 << bit;
            if let Ok(decoded) = decode_png_rgba(&rebuild(flipped), options()) {
                if decoded.pixels() != reference.as_slice() {
                    silent.push((index, bit));
                }
            }
        }
    }
    assert!(
        silent.is_empty(),
        "corrupted dynamic headers changed pixels silently: {silent:?}"
    );
    assert_eq!(
        decode_png_rgba(&rebuild(stream), options())
            .unwrap()
            .into_pixels(),
        reference,
        "the intact stream still decodes after every refusal"
    );
}

#[test]
fn profiled_encodes_are_repeatable_and_leave_their_source_untouched() {
    let dimensions = PixelDimensions::new(4, 1).unwrap();
    let pixels = vec![
        RgbaPixel::new(255, 0, 0, 255),
        RgbaPixel::new(0, 255, 0, 128),
        RgbaPixel::new(0, 0, 255, 0),
        RgbaPixel::new(200, 100, 50, 255),
    ];
    let original = pixels.clone();
    let p3 = encode_png_rgba(
        dimensions,
        &pixels,
        RgbProfile::DisplayP3,
        PngEncodeOptions::default(),
    )
    .unwrap();
    let again = encode_png_rgba(
        dimensions,
        &pixels,
        RgbProfile::DisplayP3,
        PngEncodeOptions::default(),
    )
    .unwrap();
    assert_eq!(p3.bytes(), again.bytes(), "encoding is deterministic");
    assert_eq!(pixels, original, "the borrowed source is not modified");
    let srgb = encode_png_rgba(
        dimensions,
        &pixels,
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .unwrap();
    assert_ne!(
        p3.bytes(),
        srgb.bytes(),
        "Display P3 input is converted, not copied"
    );
    let decoded = decode_png_rgba(p3.bytes(), options()).unwrap();
    assert_eq!(
        decoded.profile(),
        RgbProfile::Srgb,
        "output is always tagged sRGB"
    );
    let alphas: Vec<u8> = decoded.pixels().iter().map(|pixel| pixel.alpha).collect();
    assert_eq!(
        alphas,
        vec![255, 128, 0, 255],
        "straight alpha survives conversion"
    );
    assert_eq!(
        decoded.pixels()[0].red,
        255,
        "P3 red clips to the sRGB maximum"
    );
    assert!(decoded.pixels()[0].green == 0 && decoded.pixels()[0].blue == 0);
    assert_eq!(
        decode_png_rgba(srgb.bytes(), options())
            .unwrap()
            .into_pixels(),
        original,
        "an sRGB source is copied exactly"
    );
}
