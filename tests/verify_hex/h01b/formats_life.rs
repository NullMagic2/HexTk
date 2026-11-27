//! Module: hex_toolkit.tests.verify_hex.h01b.formats_life
//! Purpose: Prove the 24- and 32-bit PCM format identities, native masks, hardware constraint
//! records and timestamp snapshots as owned values through validation, copies and workers.
//! Created: 2026-11-25
//! Architecture: Pure records checked against the Linux UAPI identities (asound.h: S24_LE 6,
//! S32_LE 10, S24_3LE 32); workers are gated and fail through the out-of-range open refusal,
//! so typed vectors are admitted, refused and returned without any sound node.

use crate::hex_h01b_support::{
    FactoryEnd, STEREO, assert_no_sound_node, endpoint, gated_worker, request, wait,
};
use hex_toolkit::{
    AUDIO_PCM_NATIVE_MASK_BITS, AudioPcmAccess, AudioPcmAudioTimestampType, AudioPcmDirection,
    AudioPcmError, AudioPcmFormat, AudioPcmHardwareParameters, AudioPcmIntervalParameter,
    AudioPcmMaskParameter, AudioPcmNativeInterval, AudioPcmNativeMask, AudioPcmRawTimestamp,
    AudioPcmRefineRequest, AudioPcmRejection, AudioPcmState, AudioPcmStatus,
    AudioPcmTimestampClock, AudioPcmTimestampRequest, AudioPcmTimestampSnapshot,
    AudioPcmTimestampUnavailable, AudioPcmWorkerError, AudioPcmWorkerRequest,
};

use AudioPcmWorkerRequest as R;

const S24_LE: u32 = 6;
const S32_LE: u32 = 10;
const S24_3LE: u32 = 32;
const PACKED: [[u8; 3]; 2] = [[0x01, 0x02, 0x83], [0xff, 0xff, 0x7f]];
const PADDED: [i32; 2] = [0x5a00_0001, -0x0080_0000];
const SIGNED32: [i32; 2] = [i32::MIN, i32::MAX];
const UNKNOWN_INTERVAL_FLAG: u32 = 1 << 9;
const REPORT_VALID: u32 = 1 << 16;
const REPORT_TYPE_SHIFT: u32 = 17;
const LINK_TYPE: u32 = 2;
const RATE: u32 = 48_000;
const LOWER_RATE: u32 = 44_100;

/// One sample request of the given format and the matching request of a sibling format.
fn vectors(format: AudioPcmFormat) -> (R, R) {
    match format {
        AudioPcmFormat::Signed24PackedLe => (
            R::WritePacked24(PACKED.to_vec()),
            R::WritePadded24(PADDED.to_vec()),
        ),
        AudioPcmFormat::Signed24Le => (
            R::WritePadded24(PADDED.to_vec()),
            R::WriteInteger32(SIGNED32.to_vec()),
        ),
        _ => (
            R::WriteInteger32(SIGNED32.to_vec()),
            R::WritePacked24(PACKED.to_vec()),
        ),
    }
}

#[test]
fn wide_integer_formats_keep_exact_identities_masks_and_bit_exact_worker_vectors() {
    let cases = [
        (AudioPcmFormat::Signed24PackedLe, S24_3LE, 3),
        (AudioPcmFormat::Signed24Le, S24_LE, 4),
        (AudioPcmFormat::Signed32Le, S32_LE, 4),
    ];
    for (format, identity, bytes) in cases {
        assert_eq!(format.native_identity(), identity, "{format:?}");
        assert_eq!(format.sample_bytes(), bytes, "{format:?}");
        let mask = AudioPcmNativeMask::single(identity).unwrap();
        let word = identity as usize / u32::BITS as usize;
        assert_eq!(
            mask.words()[word],
            1 << (identity % u32::BITS),
            "{format:?}"
        );
        assert_eq!(
            mask.words().iter().filter(|word| **word != 0).count(),
            1,
            "{format:?}: exactly one bit in one word"
        );
        assert!(mask.contains(identity) && !mask.contains(identity + 1));
        let mut query = AudioPcmRefineRequest::new(endpoint(AudioPcmDirection::Playback));
        query
            .parameters
            .set_mask(AudioPcmMaskParameter::Format, mask);
        assert!(query.validate().is_ok(), "{format:?}");
        assert_eq!(query.parameters.mask(AudioPcmMaskParameter::Format), mask);
        assert!(request(format, &STEREO).validate().is_ok());

        let gated = gated_worker(
            AudioPcmDirection::Playback,
            format,
            AudioPcmAccess::RwInterleaved,
            &STEREO,
            FactoryEnd::Refuse,
        );
        let (own, sibling) = vectors(format);
        let expected = format!("{own:?}");
        let (back, reason) = gated.worker.submit(sibling).err().unwrap().into_parts();
        assert!(
            matches!(reason, AudioPcmRejection::WrongFormat),
            "{format:?}"
        );
        assert_ne!(format!("{back:?}"), expected);
        let mut queued = gated.worker.submit(own).unwrap();
        gated.worker.request_shutdown();
        match wait(&mut queued) {
            Err(AudioPcmWorkerError::Cancelled { request }) => {
                assert_eq!(format!("{request:?}"), expected, "returned bit-exact")
            }
            other => panic!("expected the queued cancellation, got {other:?}"),
        }
        let (own, _) = vectors(format);
        let (back, reason) = gated.worker.submit(own).err().unwrap().into_parts();
        assert!(matches!(reason, AudioPcmRejection::Closed));
        assert_eq!(format!("{back:?}"), expected);
        gated.finish();
    }
    assert!(matches!(
        AudioPcmNativeMask::single(AUDIO_PCM_NATIVE_MASK_BITS as u32),
        Err(AudioPcmError::InvalidCapabilityQuery)
    ));
    assert!(!AudioPcmNativeMask::any().contains(AUDIO_PCM_NATIVE_MASK_BITS as u32));
    let mut empty = AudioPcmRefineRequest::new(endpoint(AudioPcmDirection::Capture));
    empty.parameters.set_mask(
        AudioPcmMaskParameter::Format,
        AudioPcmNativeMask::from_words([0; 8]),
    );
    assert!(matches!(
        empty.validate(),
        Err(AudioPcmError::InvalidCapabilityQuery)
    ));
    assert_no_sound_node();
}

#[test]
fn hardware_constraints_are_independent_copies_that_revalidate_without_sticky_state() {
    let original = AudioPcmRefineRequest::new(endpoint(AudioPcmDirection::Playback));
    let mut copy = original;
    copy.parameters.set_interval(
        AudioPcmIntervalParameter::Rate,
        AudioPcmNativeInterval::from_raw(RATE, LOWER_RATE, 0),
    );
    assert!(matches!(
        copy.validate(),
        Err(AudioPcmError::InvalidCapabilityQuery)
    ));
    assert!(
        original.validate().is_ok(),
        "the original record is unaffected"
    );
    assert_eq!(
        original
            .parameters
            .interval(AudioPcmIntervalParameter::Rate),
        AudioPcmNativeInterval::any()
    );
    let flagged = AudioPcmNativeInterval::from_raw(LOWER_RATE, RATE, UNKNOWN_INTERVAL_FLAG);
    copy.parameters
        .set_interval(AudioPcmIntervalParameter::Rate, flagged);
    assert_eq!(
        copy.parameters
            .interval(AudioPcmIntervalParameter::Rate)
            .unknown_flags(),
        UNKNOWN_INTERVAL_FLAG,
        "unknown flags are preserved, not stripped"
    );
    assert!(copy.validate().is_err());
    copy.parameters.set_interval(
        AudioPcmIntervalParameter::Rate,
        AudioPcmNativeInterval::exact_integer(RATE),
    );
    assert!(copy.validate().is_ok(), "a repaired record validates again");
    assert_eq!(
        copy.parameters
            .interval(AudioPcmIntervalParameter::Rate)
            .exact_integer_value(),
        Some(RATE)
    );
    let parameters: AudioPcmHardwareParameters = copy.parameters;
    assert_eq!(parameters, copy.parameters, "records are plain copies");
    assert_ne!(parameters, original.parameters);
}

fn snapshot(report: u32) -> AudioPcmTimestampSnapshot {
    let time = |seconds, nanoseconds| AudioPcmRawTimestamp {
        seconds,
        nanoseconds,
    };
    AudioPcmTimestampSnapshot {
        status: AudioPcmStatus {
            direction: AudioPcmDirection::Capture,
            state: AudioPcmState::Running,
            trigger_timestamp: None,
            application_pointer_frames: 0,
            hardware_pointer_frames: 0,
            delay_frames: 0,
            available_frames: 0,
            peak_available_frames: 0,
            adc_overrange_events: 0,
            buffer_frames: 256,
            suspended_from: None,
        },
        clock: AudioPcmTimestampClock::Monotonic,
        request: AudioPcmTimestampRequest {
            audio_type: AudioPcmAudioTimestampType::Link,
            include_delay: false,
        },
        trigger: time(0, 0),
        reference: time(5, 10),
        driver: time(5, 1_000_000_000),
        audio: time(0, 0),
        native_report_data: report,
        native_accuracy_nanoseconds: 0,
    }
}

#[test]
fn timestamp_snapshots_answer_repeatably_and_copies_validate_independently() {
    let valid = LINK_TYPE | REPORT_VALID | (LINK_TYPE << REPORT_TYPE_SHIFT);
    let original = snapshot(valid);
    for _ in 0..2 {
        let audio = original.audio_timestamp().unwrap();
        assert_eq!(audio.actual_type, AudioPcmAudioTimestampType::Link);
        assert_eq!(
            (audio.seconds, audio.nanoseconds),
            (0, 0),
            "zero audio time is valid"
        );
        assert_eq!(
            original.trigger_timestamp(),
            Err(AudioPcmTimestampUnavailable::ZeroTimestamp)
        );
        assert_eq!(
            original.driver_timestamp(),
            Err(AudioPcmTimestampUnavailable::MalformedTimestamp)
        );
        let reference = original.reference_timestamp().unwrap();
        assert_eq!(reference.clock, AudioPcmTimestampClock::Monotonic);
        assert_eq!(original.audio_accuracy_nanoseconds(), None);
    }
    let mut copy = original;
    copy.native_report_data = LINK_TYPE;
    assert_eq!(
        copy.audio_timestamp(),
        Err(AudioPcmTimestampUnavailable::AudioReportUnavailable)
    );
    copy.native_report_data = valid | (1 << 30);
    assert_eq!(
        copy.audio_timestamp(),
        Err(AudioPcmTimestampUnavailable::UnknownReportMetadata)
    );
    assert!(
        original.audio_timestamp().is_ok(),
        "the original snapshot is unaffected"
    );
    assert_eq!(original.native_report_data, valid);
}
