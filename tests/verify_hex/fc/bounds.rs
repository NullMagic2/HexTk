//! Module: hex_toolkit.tests.verify_hex.fc.bounds
//! Purpose: Prove bounded data contracts: notification policy exports, explicit session bus
//! addresses, scroll history capacity and staged callback suppression, PNG inflate reports and
//! CPU ICC inverse-work admission.
//! Created: 2026-12-02
//! Architecture: Pure library calls; the bus test reads the runner's private no-activation bus
//! address and creates no socket; PNG streams are built here with a tiny fixed-Huffman writer.

use crate::hex_h03_png::RGBA_DYNAMIC;
use crate::hex_h04_support::{
    BLUE, IccCurveSpec, SRGB_D50_PRIMARIES, icc_bytes, scene, srgb_parametric_curve,
};
use crate::hex_h07_support::{Log, leaf};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::desktop_bus::{DesktopBusConnection, DesktopBusError};
use hex_toolkit::desktop_notifications::{
    MAX_MUTED_PRODUCTS, MAX_POLICY_DOCUMENT_BYTES, MAX_PRODUCT_ID_BYTES, NotificationError,
    NotificationPolicy, NotificationPolicyDocumentError, ProductId,
};
use hex_toolkit::icc::{IccError, IccProfile, MAX_ICC_CPU_INVERSE_WORK};
use hex_toolkit::png::{PngDecodeError, PngDecodeOptions, PngInflateReport, decode_png_rgba};
use hex_toolkit::scroll_event::{
    SCROLL_EVENT_HISTORY_CAPACITY, ScrollDispatchReport, ScrollEvent, ScrollEventController,
    ScrollEventError, ScrollEventFlags, ScrollEventPhase, ScrollHistoryReport, ScrollInput,
    ScrollStage, ScrollSuppression,
};
use hex_toolkit::vector_cpu::{CpuIccVectorError, render_vector_cpu_with_icc};
use hex_toolkit::vector_render::VectorCoverage;
use std::sync::Arc;

const MS: u64 = 1_000_000;
const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
const CRC_POLYNOMIAL: u32 = 0xedb8_8320;
const ADLER_MODULUS: u32 = 65_521;
/// zlib header for deflate with a 32 KiB window and no dictionary.
const ZLIB_HEADER: [u8; 2] = [0x78, 0x01];
/// One gray row of four samples behind filter type None.
const GRAY_ROW: [u8; 5] = [0, 10, 10, 10, 10];
const FIXED_LITERAL_BASE: u32 = 0x30;
const FIXED_LITERAL_BITS: u32 = 8;
const FIXED_LENGTH_BITS: u32 = 7;
const FIXED_DISTANCE_BITS: u32 = 5;
/// Fixed Huffman length symbol 257 encodes a three-byte match.
const MATCH_THREE: u32 = 1;
const END_OF_BLOCK: u32 = 0;
/// Per-pixel inverse work of three parametric channels: endpoints 2+2 and 48 bisection steps.
const PARAMETRIC_PIXEL_WORK: u64 = 3 * (2 + 2 + 48);

// ---- notification policy and session bus ----

#[test]
fn policy_exports_stay_bounded_and_oversized_input_changes_nothing() {
    assert!(ProductId::new(&"p".repeat(MAX_PRODUCT_ID_BYTES)).is_ok());
    assert!(matches!(
        ProductId::new(&"p".repeat(MAX_PRODUCT_ID_BYTES + 1)),
        Err(NotificationError::InvalidProduct)
    ));
    let policy = NotificationPolicy::new();
    let keys: Vec<_> = (0..MAX_MUTED_PRODUCTS)
        .map(|index| ProductId::new(&format!("{index:0>width$}", width = MAX_PRODUCT_ID_BYTES)))
        .collect::<Result<_, _>>()
        .unwrap();
    for key in &keys {
        assert!(policy.set_product_muted(key, true));
    }
    let extra = ProductId::new("extra.product").unwrap();
    assert!(
        !policy.set_product_muted(&extra, true),
        "a full policy refuses one more product"
    );
    assert_eq!(policy.config().muted_products.len(), MAX_MUTED_PRODUCTS);
    assert!(policy.set_muted(true));
    assert!(policy.set_enabled(false));
    let document = policy.export_json().unwrap();
    assert!(
        document.len() <= MAX_POLICY_DOCUMENT_BYTES,
        "the largest export fits the restore bound ({} bytes)",
        document.len()
    );
    let restored = NotificationPolicy::new();
    assert_eq!(restored.restore_json(&document).unwrap(), true);
    assert_eq!(restored.config(), policy.config(), "complete round trip");

    let mut over = policy.config();
    over.muted_products.push(extra.clone());
    assert!(matches!(
        restored.replace_config(over),
        Err(NotificationError::TooManyProducts)
    ));
    let short: Vec<String> = (0..=MAX_MUTED_PRODUCTS)
        .map(|index| format!("\"k{index}\""))
        .collect();
    let counted = format!(
        "{{\"schema_version\":1,\"enabled\":true,\"muted\":false,\"muted_products\":[{}]}}",
        short.join(",")
    );
    assert!(counted.len() <= MAX_POLICY_DOCUMENT_BYTES);
    assert!(matches!(
        restored.restore_json(&counted),
        Err(NotificationPolicyDocumentError::Policy(
            NotificationError::TooManyProducts
        ))
    ));
    let padded = format!("{}{}", document, " ".repeat(MAX_POLICY_DOCUMENT_BYTES));
    assert!(matches!(
        restored.restore_json(&padded),
        Err(NotificationPolicyDocumentError::Schema("document size"))
    ));
    assert_eq!(
        restored.config(),
        policy.config(),
        "every refusal leaves the policy unchanged"
    );

    assert!(policy.set_product_muted(&keys[0], false));
    assert!(
        policy.set_product_muted(&extra, true),
        "unmuting frees a slot for a new product"
    );
}

#[test]
fn session_addresses_refuse_malformed_lists_before_authentication() {
    let refused = |address: &str| DesktopBusConnection::connect_address(address).err();
    assert!(matches!(refused(""), Some(DesktopBusError::Address(_))));
    assert!(matches!(
        refused(&"x".repeat(4097)),
        Some(DesktopBusError::Address(_))
    ));
    assert!(matches!(
        refused(&"tcp:host=a;".repeat(33)),
        Some(DesktopBusError::Limit(_))
    ));
    assert!(matches!(
        refused("tcp:host=localhost,port=1"),
        Some(DesktopBusError::UnsupportedAddress)
    ));
    assert!(matches!(
        refused("unix:runtime=yes"),
        Some(DesktopBusError::UnsupportedAddress)
    ));
    assert!(matches!(
        refused("unix:path"),
        Some(DesktopBusError::Address(_))
    ));
    assert!(matches!(
        refused("unix:path=/a,path=/b"),
        Some(DesktopBusError::Address(_))
    ));
    assert!(matches!(
        refused("unix:guid=xyz,path=/nonexistent"),
        Some(DesktopBusError::Address(_))
    ));
    assert!(refused("unix:path=/home/x/.cache/hextk-verify/home/run/absent-bus").is_some());
    let private = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("runner private bus");
    let connection = DesktopBusConnection::connect_address(&format!("tcp:host=a;{private}"))
        .expect("a later alternative connects after an unsupported one");
    assert!(connection.unique_name().starts_with(':'));
}

// ---- scroll history and staged callbacks ----

fn smooth(dy: f64, stop: bool, ms: u64) -> ScrollEvent {
    ScrollEvent {
        input: ScrollInput::Smooth {
            dx: 0.0,
            dy,
            sequence_capable: false,
            stop,
        },
        timestamp_ns: ms * MS,
    }
}

fn sequence(dy: f64, stop: bool, ms: u64) -> ScrollEvent {
    ScrollEvent {
        input: ScrollInput::Smooth {
            dx: 0.0,
            dy,
            sequence_capable: true,
            stop,
        },
        timestamp_ns: ms * MS,
    }
}

#[test]
fn scroll_history_caps_at_sixty_four_and_counts_expired_and_dropped_samples() {
    let widget = leaf("history", 10, 10);
    let flags = ScrollEventFlags::BOTH_AXES | ScrollEventFlags::KINETIC;
    let controller = ScrollEventController::new(&widget, flags).unwrap();
    assert_eq!(controller.history_report(), ScrollHistoryReport::default());
    let extra = 6;
    for ms in 0..(SCROLL_EVENT_HISTORY_CAPACITY as u64 + extra) {
        controller.handle(smooth(1.0, false, ms)).unwrap();
    }
    assert_eq!(
        controller.history_report(),
        ScrollHistoryReport {
            samples: SCROLL_EVENT_HISTORY_CAPACITY,
            expired: 0,
            capacity_dropped: extra,
            last_timestamp_ns: Some((SCROLL_EVENT_HISTORY_CAPACITY as u64 + extra - 1) * MS),
        }
    );
    let late = 400;
    controller.handle(smooth(1.0, false, late)).unwrap();
    let report = controller.history_report();
    assert_eq!(
        report.samples, 1,
        "the 150 ms window expired every older sample"
    );
    assert_eq!(report.expired, SCROLL_EVENT_HISTORY_CAPACITY as u64);
    assert_eq!(report.capacity_dropped, extra);
    assert_eq!(
        controller.handle(smooth(1.0, false, late - 1)),
        Err(ScrollEventError::TimeWentBackwards)
    );
    assert_eq!(
        controller.history_report(),
        report,
        "a refused event changes nothing"
    );
    controller.handle(smooth(1.0, false, late)).unwrap();
    assert_eq!(
        controller.history_report().samples,
        2,
        "equal times are admitted"
    );
    controller.reset();
    let cleared = controller.history_report();
    assert_eq!(cleared.samples, 0);
    assert_eq!(
        (cleared.expired, cleared.capacity_dropped),
        (report.expired, report.capacity_dropped),
        "reset clears samples without counting them"
    );
    assert_eq!(
        cleared.last_timestamp_ns,
        Some(late * MS),
        "time policy kept"
    );
}

#[test]
fn staged_scroll_callbacks_stop_after_reset_reentry_ineligibility_and_panic() {
    let widget = leaf("stages", 10, 10);
    let flags = ScrollEventFlags::BOTH_AXES | ScrollEventFlags::KINETIC;
    let controller = ScrollEventController::new(&widget, flags).unwrap();
    let log = Log::default();
    let mode = std::rc::Rc::new(std::cell::Cell::new(0u8));
    let (sink, weak, stage_mode) = (log.clone(), controller.downgrade(), mode.clone());
    controller.connect_begin(move || {
        sink.push("begin");
        if stage_mode.get() == 1 {
            weak.upgrade().unwrap().reset();
        }
    });
    let (sink, weak, stage_mode, target) = (
        log.clone(),
        controller.downgrade(),
        mode.clone(),
        widget.clone(),
    );
    controller.connect_scroll(move |delta| {
        sink.push(format!("scroll {}", delta.dy));
        match stage_mode.get() {
            3 => target.set_sensitive(false).unwrap(),
            4 => panic!("scroll handler panic injected by the test"),
            5 => {
                stage_mode.set(0);
                weak.upgrade()
                    .unwrap()
                    .handle(smooth(1.0, false, delta.event.timestamp_ns / MS))
                    .unwrap();
            }
            _ => {}
        }
    });
    let (sink, weak, stage_mode) = (log.clone(), controller.downgrade(), mode.clone());
    controller.connect_end(move || {
        sink.push("end");
        if stage_mode.get() == 2 {
            stage_mode.set(0);
            let controller = weak.upgrade().unwrap();
            controller.handle(smooth(0.5, false, 30)).unwrap();
        }
    });
    let sink = log.clone();
    controller.connect_decelerate(move |_| sink.push("decelerate"));

    mode.set(1);
    controller.handle(sequence(2.0, false, 10)).unwrap();
    assert_eq!(log.take(), ["begin"], "a reset in begin suppresses scroll");
    assert_eq!(
        controller.last_dispatch(),
        Some(ScrollDispatchReport {
            timestamp_ns: 10 * MS,
            completed: Some(ScrollStage::Begin),
            suppressed: Some((ScrollStage::Scroll, ScrollSuppression::Reset)),
        })
    );
    assert_eq!(controller.history_report().samples, 0);

    mode.set(2);
    controller.handle(sequence(1.0, false, 20)).unwrap();
    controller.handle(sequence(1.0, true, 25)).unwrap();
    assert_eq!(
        log.take(),
        ["begin", "scroll 1", "scroll 1", "end", "scroll 0.5"],
        "a nested event in end suppresses deceleration"
    );
    assert_eq!(
        controller.last_dispatch().unwrap().suppressed,
        Some((ScrollStage::Decelerate, ScrollSuppression::Reentered))
    );

    mode.set(0);
    controller.handle(sequence(1.0, false, 40)).unwrap();
    mode.set(3);
    controller.handle(sequence(1.0, true, 45)).unwrap();
    assert_eq!(log.take(), ["begin", "scroll 1", "scroll 1"]);
    assert_eq!(
        controller.last_dispatch().unwrap().suppressed,
        Some((ScrollStage::End, ScrollSuppression::Ineligible))
    );
    assert_eq!(
        controller.phase(),
        ScrollEventPhase::Active,
        "state committed before the suppressed stage stays"
    );
    widget.set_sensitive(true).unwrap();
    mode.set(0);
    controller.handle(sequence(0.0, true, 50)).unwrap();
    assert_eq!(log.take(), ["end", "decelerate"], "a later stop still ends");

    mode.set(4);
    let samples = controller.history_report().samples;
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        controller.handle(sequence(3.0, false, 60))
    }));
    assert!(unwound.is_err(), "the panic unwinds to the caller");
    assert_eq!(log.take(), ["begin", "scroll 3"]);
    assert_eq!(
        controller.last_dispatch().unwrap().suppressed,
        Some((ScrollStage::Scroll, ScrollSuppression::Panicked))
    );
    assert_eq!(
        controller.history_report().samples,
        samples + 1,
        "the committed sample survives the panic"
    );
    mode.set(5);
    controller.handle(smooth(1.0, false, 70)).unwrap();
    assert_eq!(
        log.take(),
        ["scroll 1", "scroll 1"],
        "the controller keeps working and nests inside scroll"
    );
    let last = controller.last_dispatch().unwrap();
    assert_eq!(
        (last.timestamp_ns, last.completed, last.suppressed),
        (70 * MS, Some(ScrollStage::Scroll), None),
        "the outer call finishes last; no later stage was due"
    );
    drop(controller);
    widget.destroy();
}

// ---- PNG inflate reports ----

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ CRC_POLYNOMIAL
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut low, mut high) = (1u32, 0u32);
    for &byte in bytes {
        low = (low + u32::from(byte)) % ADLER_MODULUS;
        high = (high + low) % ADLER_MODULUS;
    }
    (high << 16) | low
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    bit: u32,
}

impl Bits {
    fn put(&mut self, value: u32, count: u32) {
        for index in 0..count {
            if self.bit == 0 {
                self.bytes.push(0);
            }
            let last = self.bytes.last_mut().unwrap();
            *last |= (((value >> index) & 1) as u8) << self.bit;
            self.bit = (self.bit + 1) % 8;
        }
    }

    /// Huffman codes are packed most significant bit first.
    fn code(&mut self, code: u32, length: u32) {
        for index in (0..length).rev() {
            self.put((code >> index) & 1, 1);
        }
    }

    fn align(&mut self) {
        self.bit = 0;
    }
}

/// zlib stream: a stored block with the filter byte, then a final fixed block with one literal
/// and one three-byte back-reference at distance one.
fn mixed_zlib() -> Vec<u8> {
    let mut bits = Bits::default();
    bits.put(0, 1);
    bits.put(0, 2);
    bits.align();
    for byte in [1u8, 0, 0xfe, 0xff, GRAY_ROW[0]] {
        bits.put(u32::from(byte), 8);
    }
    bits.put(1, 1);
    bits.put(1, 2);
    bits.code(
        FIXED_LITERAL_BASE + u32::from(GRAY_ROW[1]),
        FIXED_LITERAL_BITS,
    );
    bits.code(MATCH_THREE, FIXED_LENGTH_BITS);
    bits.code(0, FIXED_DISTANCE_BITS);
    bits.code(END_OF_BLOCK, FIXED_LENGTH_BITS);
    let mut stream = ZLIB_HEADER.to_vec();
    stream.extend(bits.bytes);
    stream.extend(adler32(&GRAY_ROW).to_be_bytes());
    stream
}

fn chunk(output: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    output.extend((data.len() as u32).to_be_bytes());
    let mut typed = kind.to_vec();
    typed.extend_from_slice(data);
    output.extend_from_slice(&typed);
    output.extend(crc32(&typed).to_be_bytes());
}

fn gray_png() -> Vec<u8> {
    let mut file = PNG_SIGNATURE.to_vec();
    let mut header = 4u32.to_be_bytes().to_vec();
    header.extend(1u32.to_be_bytes());
    header.extend([8, 0, 0, 0, 0]);
    chunk(&mut file, b"IHDR", &header);
    chunk(&mut file, b"IDAT", &mixed_zlib());
    chunk(&mut file, b"IEND", &[]);
    file
}

fn srgb() -> PngDecodeOptions {
    PngDecodeOptions {
        unmarked_profile: Some(RgbProfile::Srgb),
        ..PngDecodeOptions::default()
    }
}

#[test]
fn inflate_reports_count_block_kinds_and_byte_origins_and_failures_leave_the_source() {
    let file = gray_png();
    let decoded = decode_png_rgba(&file, srgb()).unwrap();
    assert_eq!(
        decoded.inflate_report(),
        PngInflateReport {
            stored_blocks: 1,
            fixed_blocks: 1,
            dynamic_blocks: 0,
            stored_bytes: 1,
            literal_bytes: 1,
            backreference_bytes: 3,
        }
    );
    assert!(decoded.pixels().iter().all(|pixel| pixel.red == 10));
    let report = decoded.inflate_report();
    drop(decoded.into_pixels());
    assert_eq!(
        report.backreference_bytes, 3,
        "the report is owned and Copy"
    );
    assert_eq!(
        decode_png_rgba(&file, srgb()).unwrap().inflate_report(),
        report,
        "decoders keep no shared counters"
    );

    let dynamic = decode_png_rgba(RGBA_DYNAMIC, srgb()).unwrap();
    let counts = dynamic.inflate_report();
    let dimensions = dynamic.dimensions();
    let filtered = dimensions.height() as usize * (1 + 4 * dimensions.width() as usize);
    assert!(counts.dynamic_blocks >= 1);
    assert_eq!(
        counts.stored_bytes + counts.literal_bytes + counts.backreference_bytes,
        filtered,
        "every filtered byte has exactly one origin"
    );

    let original = file.clone();
    let tight = PngDecodeOptions {
        max_decoded_bytes: GRAY_ROW.len() - 1,
        ..srgb()
    };
    assert!(matches!(
        decode_png_rgba(&file, tight),
        Err(PngDecodeError::ByteLimit)
    ));
    let input_bound = PngDecodeOptions {
        max_bytes: file.len() - 1,
        ..srgb()
    };
    assert!(matches!(
        decode_png_rgba(&file, input_bound),
        Err(PngDecodeError::ByteLimit)
    ));
    let mut corrupt = file.clone();
    let checksum = corrupt.len() - 12 - 5;
    corrupt[checksum] ^= 1;
    assert!(decode_png_rgba(&corrupt, srgb()).is_err());
    assert_eq!(file, original, "the borrowed source is never changed");
}

// ---- CPU ICC inverse-work admission ----

fn parametric_profile() -> Arc<IccProfile> {
    let curve = srgb_parametric_curve();
    let bytes = icc_bytes(SRGB_D50_PRIMARIES, [curve.clone(), curve.clone(), curve]);
    Arc::new(IccProfile::parse(&bytes).unwrap())
}

#[test]
fn cpu_icc_work_is_admitted_per_pixel_before_storage_and_refusals_change_nothing() {
    let profile = parametric_profile();
    assert_eq!(profile.inverse_work().per_pixel, PARAMETRIC_PIXEL_WORK);
    let edge = MAX_ICC_CPU_INVERSE_WORK / PARAMETRIC_PIXEL_WORK;
    let admitted = profile.admit_inverse_work(edge).unwrap();
    assert_eq!(admitted.total, edge * PARAMETRIC_PIXEL_WORK);
    assert!(admitted.total <= MAX_ICC_CPU_INVERSE_WORK);
    assert!(matches!(
        profile.admit_inverse_work(edge + 1),
        Err(IccError::WorkLimit { required, limit })
            if required == (edge + 1) * PARAMETRIC_PIXEL_WORK && limit == MAX_ICC_CPU_INVERSE_WORK
    ));
    let full_hd = 1920 * 1080;
    assert!(
        profile.admit_inverse_work(full_hd).is_err(),
        "three parametric channels at 1080p exceed the cap"
    );
    assert!(matches!(
        profile.admit_inverse_work(u64::MAX),
        Err(IccError::WorkLimit {
            required: u64::MAX,
            ..
        })
    ));
    assert_eq!(profile.admit_inverse_work(0).unwrap().total, 0);
    let gamma = icc_bytes(
        SRGB_D50_PRIMARIES,
        std::array::from_fn(|_| IccCurveSpec::Gamma(0x0233)),
    );
    let gamma = IccProfile::parse(&gamma).unwrap();
    assert!(
        gamma.admit_inverse_work(full_hd).is_ok(),
        "cheap gamma inverses fit the same frame"
    );

    let owners = Arc::strong_count(&profile);
    let large = Arc::new(scene(1000, 1000, BLUE, VectorCoverage::Center, &[]));
    assert!(matches!(
        render_vector_cpu_with_icc(&large, profile.clone()),
        Err(CpuIccVectorError::Profile(IccError::WorkLimit { .. }))
    ));
    assert_eq!(
        Arc::strong_count(&profile),
        owners,
        "the refused pass keeps no profile owner"
    );
    let small = scene(4, 4, BLUE, VectorCoverage::Center, &[]);
    let surface = render_vector_cpu_with_icc(&small, profile.clone()).unwrap();
    assert_eq!(
        surface.dimensions().pixel_count(),
        16,
        "the same profile still renders"
    );
    assert_eq!(Arc::strong_count(&profile), owners);
}
