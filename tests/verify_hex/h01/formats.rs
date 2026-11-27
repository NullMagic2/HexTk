//! Module: hex_toolkit.tests.verify_hex.h01.formats
//! Purpose: Prove channel-map TLV parsing and the pure PCM format, capability, request and
//! timestamp value types.
//! Created: 2026-11-18
//! Architecture: Hand-built native words and records exercise the parsers and accessors.
//! The only device call is AudioPcmDevice::open on out-of-range indices, which the open path
//! refuses before any filesystem access.

use crate::hex_h01_support::{STEREO, request, unreachable_endpoint};
use hex_toolkit::ChannelPosition::FrontLeft;
use hex_toolkit::{
    AUDIO_CHANNEL_MAP_DRIVER_SPECIFIC, AUDIO_CHANNEL_MAP_PHASE_INVERSE,
    AUDIO_PCM_ACCESS_MMAP_INTERLEAVED, AUDIO_PCM_ACCESS_RW_INTERLEAVED,
    AUDIO_PCM_ACCESS_RW_NONINTERLEAVED, AUDIO_PCM_INTERVAL_EMPTY, AUDIO_PCM_INTERVAL_INTEGER,
    AUDIO_PCM_INTERVAL_OPEN_MAXIMUM, AUDIO_PCM_INTERVAL_OPEN_MINIMUM, AUDIO_PCM_NATIVE_MASK_BITS,
    AUDIO_PCM_PACKED24_SAMPLE_BYTES, AudioChannelMapCatalog, AudioChannelMapError,
    AudioChannelMapKind, AudioChannelMapPosition, AudioChannelMapStandardPosition, AudioPcmAccess,
    AudioPcmAudioTimestampType, AudioPcmDelayUnavailable, AudioPcmDevice, AudioPcmDirection,
    AudioPcmEndpoint, AudioPcmError, AudioPcmFormat, AudioPcmIntervalParameter,
    AudioPcmMaskParameter, AudioPcmNativeInterval, AudioPcmNativeMask, AudioPcmRawTimestamp,
    AudioPcmRefineRequest, AudioPcmState, AudioPcmStatus, AudioPcmTimestampClock,
    AudioPcmTimestampRequest, AudioPcmTimestampSnapshot, AudioPcmTimestampUnavailable,
    MAX_AUDIO_CHANNEL_MAP_CHANNELS, MAX_AUDIO_CHANNEL_MAP_TLV_BYTES, MAX_AUDIO_CHANNEL_MAPS,
    MAX_AUDIO_PCM_CARD_INDEX, MAX_AUDIO_PCM_DEVICE_INDEX, MAX_AUDIO_PCM_RATE, MAX_PCM_FRAMES,
};

const CONTAINER: u32 = 0;
const FIXED: u32 = 0x101;
const VARIABLE: u32 = 0x102;
const PAIRED: u32 = 0x103;
const DB_SCALE: u32 = 1;
const WORD: u32 = 4;
const FL: u32 = 3;
const FR: u32 = 4;
const FC: u32 = 7;
const LFE: u32 = 8;
const FUTURE_CODE: u32 = 37;
const UNKNOWN_FLAG: u32 = 1 << 20;
const REPORT_VALID: u32 = 1 << 16;
const REPORT_TYPE_SHIFT: u32 = 17;
const REPORT_ACCURACY: u32 = 1 << 21;
const DELAY_BIT: u32 = 1 << 4;
const ACCURACY_NS: u32 = 250;
const BUFFER: usize = 256;

fn record(kind: u32, payload: &[u32]) -> Vec<u32> {
    let mut words = vec![kind, payload.len() as u32 * WORD];
    words.extend_from_slice(payload);
    words
}

fn container(records: &[Vec<u32>]) -> Vec<u32> {
    record(CONTAINER, &records.concat())
}

fn status(state: AudioPcmState, available: u64) -> AudioPcmStatus {
    AudioPcmStatus {
        direction: AudioPcmDirection::Playback,
        state,
        trigger_timestamp: None,
        application_pointer_frames: 0,
        hardware_pointer_frames: 0,
        delay_frames: -3,
        available_frames: available,
        peak_available_frames: available,
        adc_overrange_events: 0,
        buffer_frames: BUFFER,
        suspended_from: None,
    }
}

fn snapshot(report: u32, audio: AudioPcmRawTimestamp) -> AudioPcmTimestampSnapshot {
    let valid = AudioPcmRawTimestamp {
        seconds: 12,
        nanoseconds: 500,
    };
    AudioPcmTimestampSnapshot {
        status: status(AudioPcmState::Running, 0),
        clock: AudioPcmTimestampClock::MonotonicRaw,
        request: AudioPcmTimestampRequest {
            audio_type: AudioPcmAudioTimestampType::Link,
            include_delay: true,
        },
        trigger: AudioPcmRawTimestamp {
            seconds: 0,
            nanoseconds: 0,
        },
        reference: valid,
        driver: AudioPcmRawTimestamp {
            seconds: -1,
            nanoseconds: 0,
        },
        audio,
        native_report_data: report,
        native_accuracy_nanoseconds: ACCURACY_NS,
    }
}

#[test]
fn channel_map_single_record_keeps_kind_order_and_standard_identities() {
    let catalog = AudioChannelMapCatalog::from_tlv(&record(FIXED, &[FR, FL])).unwrap();
    assert_eq!(catalog.maps().len(), 1);
    let map = &catalog.maps()[0];
    assert_eq!(map.kind(), AudioChannelMapKind::Fixed);
    assert_eq!(map.kind().tlv_type(), FIXED);
    assert_eq!(map.channel_count(), 2);
    let standard: Vec<_> = map
        .positions()
        .iter()
        .map(|p| p.standard_position())
        .collect();
    assert_eq!(
        standard,
        [
            Some(AudioChannelMapStandardPosition::FrontRight),
            Some(AudioChannelMapStandardPosition::FrontLeft)
        ]
    );
    assert_eq!(AudioChannelMapKind::Variable.tlv_type(), VARIABLE);
    assert_eq!(AudioChannelMapKind::Paired.tlv_type(), PAIRED);
}

#[test]
fn channel_map_container_retains_variable_paired_duplicate_and_odd_forms() {
    let words = container(&[
        record(VARIABLE, &[FL, FR, FC, LFE]),
        record(PAIRED, &[FL, FR, FC]),
        record(FIXED, &[FL, FL]),
    ]);
    let catalog = AudioChannelMapCatalog::from_tlv(&words).unwrap();
    let kinds: Vec<_> = catalog.maps().iter().map(|map| map.kind()).collect();
    assert_eq!(
        kinds,
        [
            AudioChannelMapKind::Variable,
            AudioChannelMapKind::Paired,
            AudioChannelMapKind::Fixed
        ]
    );
    assert_eq!(
        catalog.maps()[1].channel_count(),
        3,
        "odd paired forms are kept unswapped"
    );
    let raw: Vec<_> = catalog.maps()[2]
        .positions()
        .iter()
        .map(|p| p.raw())
        .collect();
    assert_eq!(raw, [FL, FL], "duplicates are retained without inference");
    assert_eq!(catalog.clone(), catalog);
}

#[test]
fn channel_map_positions_preserve_raw_flags_and_refuse_unknown_semantics() {
    let inverted = AudioChannelMapPosition::from_raw(FC | AUDIO_CHANNEL_MAP_PHASE_INVERSE);
    assert!(inverted.phase_inverted());
    assert!(!inverted.driver_specific());
    assert_eq!(inverted.position_code(), FC as u16);
    assert_eq!(
        inverted.standard_position(),
        Some(AudioChannelMapStandardPosition::FrontCenter)
    );

    let driver = AudioChannelMapPosition::from_raw(FL | AUDIO_CHANNEL_MAP_DRIVER_SPECIFIC);
    assert!(driver.driver_specific());
    assert_eq!(driver.standard_position(), None);
    let unknown_flag = AudioChannelMapPosition::from_raw(FL | UNKNOWN_FLAG);
    assert_eq!(unknown_flag.unknown_flags(), UNKNOWN_FLAG);
    assert_eq!(unknown_flag.standard_position(), None);
    assert_eq!(
        AudioChannelMapPosition::from_raw(FUTURE_CODE).standard_position(),
        None
    );
    assert_eq!(
        AudioChannelMapPosition::from_raw(0).standard_position(),
        Some(AudioChannelMapStandardPosition::Unknown)
    );
    assert_eq!(
        AudioChannelMapPosition::from_raw(FUTURE_CODE - 1).standard_position(),
        Some(AudioChannelMapStandardPosition::BottomRightCenter)
    );
    let words = record(FIXED, &[driver.raw(), unknown_flag.raw(), FUTURE_CODE]);
    let catalog = AudioChannelMapCatalog::from_tlv(&words).unwrap();
    assert_eq!(catalog.maps()[0].positions()[1].raw(), FL | UNKNOWN_FLAG);
}

#[test]
fn channel_map_framing_errors_name_the_offending_header() {
    use AudioChannelMapError as E;
    let parse = |words: &[u32]| AudioChannelMapCatalog::from_tlv(words).err();
    assert_eq!(parse(&[]), Some(E::TruncatedHeader { word_offset: 0 }));
    assert_eq!(parse(&[FIXED]), Some(E::TruncatedHeader { word_offset: 0 }));
    assert_eq!(
        parse(&[FIXED, 6, FL, FR]),
        Some(E::LengthNotWordAligned {
            word_offset: 0,
            bytes: 6
        })
    );
    assert_eq!(
        parse(&[FIXED, 12, FL, FR]),
        Some(E::LengthMismatch {
            word_offset: 0,
            bytes: 12
        })
    );
    assert_eq!(
        parse(&[FIXED, 4, FL, FR]),
        Some(E::LengthMismatch {
            word_offset: 0,
            bytes: 4
        })
    );
    assert_eq!(
        parse(&record(DB_SCALE, &[0, 0])),
        Some(E::UnsupportedTlv {
            kind: DB_SCALE,
            word_offset: 0
        })
    );
    assert_eq!(
        parse(&record(FIXED, &[])),
        Some(E::InvalidChannelCount { channels: 0 })
    );
    let nested = container(&[record(FIXED, &[FL]), container(&[record(FIXED, &[FR])])]);
    assert_eq!(parse(&nested), Some(E::NestedContainer { word_offset: 5 }));
    let inner_overrun = vec![CONTAINER, 12, FIXED, 8, FL];
    assert_eq!(
        parse(&inner_overrun),
        Some(E::LengthMismatch {
            word_offset: 2,
            bytes: 8
        })
    );
    let inner_truncated = vec![CONTAINER, 4, FIXED];
    assert_eq!(
        parse(&inner_truncated),
        Some(E::TruncatedHeader { word_offset: 2 })
    );
    assert!(
        E::TooManyMaps { word_offset: 0 }
            .to_string()
            .contains("TooManyMaps")
    );
}

#[test]
fn channel_map_limits_bound_bytes_positions_and_map_count() {
    let parse = |words: &[u32]| AudioChannelMapCatalog::from_tlv(words);
    let widest = vec![FC; MAX_AUDIO_CHANNEL_MAP_CHANNELS];
    assert_eq!(
        parse(&record(FIXED, &widest)).unwrap().maps()[0].channel_count(),
        128
    );
    let too_wide = vec![FC; MAX_AUDIO_CHANNEL_MAP_CHANNELS + 1];
    assert_eq!(
        parse(&record(FIXED, &too_wide)).err(),
        Some(AudioChannelMapError::InvalidChannelCount { channels: 129 })
    );
    let word_limit = MAX_AUDIO_CHANNEL_MAP_TLV_BYTES / WORD as usize;
    let mut oversized = record(FIXED, &vec![FC; MAX_AUDIO_CHANNEL_MAP_CHANNELS]);
    oversized.resize(word_limit + 1, 0);
    assert_eq!(
        parse(&oversized).err(),
        Some(AudioChannelMapError::InputTooLarge)
    );

    let maps: Vec<_> = (0..MAX_AUDIO_CHANNEL_MAPS)
        .map(|_| record(FIXED, &[FL]))
        .collect();
    assert_eq!(
        parse(&container(&maps)).unwrap().maps().len(),
        MAX_AUDIO_CHANNEL_MAPS
    );
    let mut extra = maps.clone();
    extra.push(record(FIXED, &[FR]));
    let first_extra = 2 + MAX_AUDIO_CHANNEL_MAPS * 3;
    assert_eq!(
        parse(&container(&extra)).err(),
        Some(AudioChannelMapError::TooManyMaps {
            word_offset: first_extra
        })
    );
    let exact: Vec<_> = (0..(word_limit - 2) / 3)
        .map(|_| record(FIXED, &[FL]))
        .collect();
    assert!(exact.len() > MAX_AUDIO_CHANNEL_MAPS);
    assert!(
        parse(&container(&exact)).is_err(),
        "a full 4096-byte container still obeys the bound"
    );
}

#[test]
fn pcm_formats_and_access_keep_exact_native_identities_and_physical_widths() {
    let expected = [
        (AudioPcmFormat::FloatLe, 14, 4),
        (AudioPcmFormat::Signed16Le, 2, 2),
        (AudioPcmFormat::Signed32Le, 10, 4),
        (AudioPcmFormat::Signed24Le, 6, 4),
        (
            AudioPcmFormat::Signed24PackedLe,
            32,
            AUDIO_PCM_PACKED24_SAMPLE_BYTES,
        ),
    ];
    for (format, identity, bytes) in expected {
        assert_eq!(format.native_identity(), identity, "{format:?}");
        assert_eq!(format.sample_bytes(), bytes, "{format:?}");
    }
    assert_eq!(
        AudioPcmAccess::MmapInterleaved.native_identity(),
        AUDIO_PCM_ACCESS_MMAP_INTERLEAVED
    );
    assert_eq!(
        AudioPcmAccess::RwInterleaved.native_identity(),
        AUDIO_PCM_ACCESS_RW_INTERLEAVED
    );
    assert_eq!(
        AudioPcmAccess::RwNonInterleaved.native_identity(),
        AUDIO_PCM_ACCESS_RW_NONINTERLEAVED
    );
    assert_eq!(AudioPcmMaskParameter::Format.native_index(), 1);
    assert_eq!(AudioPcmIntervalParameter::Rate.native_index(), 11);
    assert_eq!(AudioPcmIntervalParameter::TickTime.native_index(), 19);
}

#[test]
fn native_masks_and_intervals_preserve_raw_words_bounds_and_flags() {
    let float = AudioPcmNativeMask::single(AudioPcmFormat::FloatLe.native_identity()).unwrap();
    assert!(float.contains(14));
    assert!(!float.contains(2));
    assert!(!float.contains(AUDIO_PCM_NATIVE_MASK_BITS as u32));
    assert_eq!(float.words()[0], 1 << 14);
    assert!(matches!(
        AudioPcmNativeMask::single(AUDIO_PCM_NATIVE_MASK_BITS as u32),
        Err(AudioPcmError::InvalidCapabilityQuery)
    ));
    let high = AudioPcmNativeMask::single(255).unwrap();
    assert_eq!(high.words()[7], 1 << 31);
    assert!(AudioPcmNativeMask::from_words([0; 8]).is_empty());
    assert!(!AudioPcmNativeMask::any().is_empty());

    let exact = AudioPcmNativeInterval::exact_integer(48_000);
    assert_eq!(exact.exact_integer_value(), Some(48_000));
    assert!(exact.integer());
    let open = AudioPcmNativeInterval::from_raw(
        44_100,
        48_000,
        AUDIO_PCM_INTERVAL_OPEN_MINIMUM | AUDIO_PCM_INTERVAL_OPEN_MAXIMUM,
    );
    assert!(open.open_minimum() && open.open_maximum());
    assert_eq!(open.exact_integer_value(), None);
    let unknown = AudioPcmNativeInterval::from_raw(2, 2, AUDIO_PCM_INTERVAL_INTEGER | 1 << 9);
    assert_eq!(unknown.unknown_flags(), 1 << 9);
    assert_eq!(
        unknown.exact_integer_value(),
        None,
        "unknown flags never collapse to a value"
    );
    let empty = AudioPcmNativeInterval::from_raw(1, 1, AUDIO_PCM_INTERVAL_EMPTY);
    assert!(empty.is_empty());
    assert_eq!(
        (empty.minimum(), empty.maximum(), empty.flags()),
        (1, 1, AUDIO_PCM_INTERVAL_EMPTY)
    );
    let any = AudioPcmNativeInterval::any();
    assert_eq!((any.minimum(), any.maximum()), (0, u32::MAX));
}

#[test]
fn refine_request_validates_endpoint_masks_and_interval_consistency_without_io() {
    let endpoint = AudioPcmEndpoint {
        card_index: MAX_AUDIO_PCM_CARD_INDEX,
        device_index: MAX_AUDIO_PCM_DEVICE_INDEX,
        direction: AudioPcmDirection::Capture,
    };
    let request = AudioPcmRefineRequest::new(endpoint);
    assert!(request.avoid_resampling);
    assert!(request.validate().is_ok());
    let rate = AudioPcmIntervalParameter::Rate;
    assert_eq!(
        request.parameters.interval(rate),
        AudioPcmNativeInterval::any()
    );

    let invalid = |change: &dyn Fn(&mut AudioPcmRefineRequest)| {
        let mut copy = request;
        change(&mut copy);
        matches!(copy.validate(), Err(AudioPcmError::InvalidCapabilityQuery))
    };
    assert!(invalid(&|r| r.parameters.set_mask(
        AudioPcmMaskParameter::Format,
        AudioPcmNativeMask::from_words([0; 8])
    )));
    assert!(invalid(&|r| r
        .parameters
        .set_interval(rate, AudioPcmNativeInterval::from_raw(9, 8, 0))));
    assert!(invalid(&|r| r.parameters.set_interval(
        rate,
        AudioPcmNativeInterval::from_raw(1, 2, 1 << 9)
    )));
    assert!(invalid(&|r| r.parameters.set_interval(
        rate,
        AudioPcmNativeInterval::from_raw(1, 1, AUDIO_PCM_INTERVAL_EMPTY)
    )));
    assert!(invalid(&|r| r.parameters.set_interval(
        rate,
        AudioPcmNativeInterval::from_raw(1, 1, AUDIO_PCM_INTERVAL_OPEN_MINIMUM)
    )));
    let open_integer = AUDIO_PCM_INTERVAL_INTEGER
        | AUDIO_PCM_INTERVAL_OPEN_MINIMUM
        | AUDIO_PCM_INTERVAL_OPEN_MAXIMUM;
    assert!(invalid(&|r| r.parameters.set_interval(
        rate,
        AudioPcmNativeInterval::from_raw(1, 2, open_integer)
    )));
    let mut narrowed = request;
    narrowed
        .parameters
        .set_interval(rate, AudioPcmNativeInterval::from_raw(1, 3, open_integer));
    narrowed.parameters.set_mask(
        AudioPcmMaskParameter::Format,
        AudioPcmNativeMask::single(14).unwrap(),
    );
    assert!(narrowed.validate().is_ok());
    assert_eq!(
        narrowed
            .parameters
            .mask(AudioPcmMaskParameter::Format)
            .words()[0],
        1 << 14
    );

    let mut far = request;
    far.endpoint.card_index = MAX_AUDIO_PCM_CARD_INDEX + 1;
    assert!(matches!(
        far.validate(),
        Err(AudioPcmError::InvalidEndpoint)
    ));
}

#[test]
fn pcm_request_validation_bounds_rate_channels_and_whole_periods() {
    let valid = request(AudioPcmFormat::FloatLe, &STEREO);
    assert!(valid.validate().is_ok());
    let invalid = |change: &dyn Fn(&mut hex_toolkit::AudioPcmRequest)| {
        let mut copy = valid.clone();
        change(&mut copy);
        matches!(copy.validate(), Err(AudioPcmError::InvalidConfiguration))
    };
    assert!(invalid(&|r| r.rate = 0));
    assert!(invalid(&|r| r.rate = MAX_AUDIO_PCM_RATE + 1));
    assert!(invalid(&|r| r.positions.clear()));
    assert!(invalid(&|r| r.positions = vec![FrontLeft, FrontLeft]));
    assert!(invalid(&|r| r.positions =
        hex_toolkit::SoundMode::Surround71
            .channels()
            .iter()
            .copied()
            .chain([hex_toolkit::ChannelPosition::RearLeftCenter])
            .collect()));
    assert!(invalid(&|r| r.period_frames = 0));
    assert!(invalid(&|r| r.period_frames = MAX_PCM_FRAMES + 1));
    assert!(invalid(&|r| r.buffer_frames = r.period_frames));
    assert!(invalid(&|r| r.buffer_frames = r.period_frames * 2 + 1));
    assert!(invalid(&|r| r.buffer_frames = MAX_PCM_FRAMES * 2));
    let mut widest = valid.clone();
    widest.positions = hex_toolkit::SoundMode::Surround71.channels().to_vec();
    widest.rate = MAX_AUDIO_PCM_RATE;
    assert!(widest.validate().is_ok());
}

#[test]
fn pcm_device_open_refuses_out_of_range_endpoints_before_any_node_access() {
    for direction in [AudioPcmDirection::Playback, AudioPcmDirection::Capture] {
        let card = unreachable_endpoint(direction);
        assert!(matches!(
            AudioPcmDevice::open(card),
            Err(AudioPcmError::InvalidEndpoint)
        ));
        let device = AudioPcmEndpoint {
            card_index: 0,
            device_index: MAX_AUDIO_PCM_DEVICE_INDEX + 1,
            direction,
        };
        assert!(matches!(
            AudioPcmDevice::open(device),
            Err(AudioPcmError::InvalidEndpoint)
        ));
    }
    let error = AudioPcmError::InvalidEndpoint;
    assert!(error.to_string().contains("InvalidEndpoint"));
    assert!(std::error::Error::source(&error).is_none());
}

#[test]
fn timestamp_accessors_validate_ranges_report_metadata_and_actual_type() {
    let audio = AudioPcmRawTimestamp {
        seconds: 0,
        nanoseconds: 0,
    };
    let request_bits = AudioPcmAudioTimestampType::Link as u32 | DELAY_BIT;
    let dma_report = request_bits | REPORT_VALID | (1 << REPORT_TYPE_SHIFT);
    let observed = snapshot(dma_report | REPORT_ACCURACY, audio);
    assert_eq!(
        observed.trigger_timestamp(),
        Err(AudioPcmTimestampUnavailable::ZeroTimestamp)
    );
    let reference = observed.reference_timestamp().unwrap();
    assert_eq!(reference.clock, AudioPcmTimestampClock::MonotonicRaw);
    assert_eq!((reference.seconds, reference.nanoseconds), (12, 500));
    assert_eq!(
        observed.driver_timestamp(),
        Err(AudioPcmTimestampUnavailable::MalformedTimestamp)
    );
    let actual = observed.audio_timestamp().unwrap();
    assert_eq!(
        actual.actual_type,
        AudioPcmAudioTimestampType::Dma,
        "fallback type is reported"
    );
    assert_eq!(
        (actual.seconds, actual.nanoseconds),
        (0, 0),
        "zero audio time is valid"
    );
    assert_eq!(observed.audio_accuracy_nanoseconds(), Some(ACCURACY_NS));
    assert_eq!(
        snapshot(dma_report, audio).audio_accuracy_nanoseconds(),
        None
    );

    use AudioPcmTimestampUnavailable as U;
    let check = |report: u32, audio: AudioPcmRawTimestamp, expected: U| {
        assert_eq!(snapshot(report, audio).audio_timestamp(), Err(expected));
        assert_eq!(snapshot(report, audio).audio_accuracy_nanoseconds(), None);
    };
    check(request_bits, audio, U::AudioReportUnavailable);
    check(dma_report | 1 << 25, audio, U::UnknownReportMetadata);
    check(dma_report & !DELAY_BIT, audio, U::UnknownReportMetadata);
    check(request_bits | REPORT_VALID, audio, U::UnsupportedAudioType);
    check(
        request_bits | REPORT_VALID | (6 << REPORT_TYPE_SHIFT),
        audio,
        U::UnsupportedAudioType,
    );
    let bad_nanos = AudioPcmRawTimestamp {
        seconds: 1,
        nanoseconds: 1_000_000_000,
    };
    check(dma_report, bad_nanos, U::MalformedTimestamp);
    assert_eq!(U::from(AudioPcmDelayUnavailable::Xrun), U::Xrun);
    assert_eq!(
        U::from(AudioPcmDelayUnavailable::Unsupported),
        U::Unsupported
    );
    assert_eq!(
        U::from(AudioPcmDelayUnavailable::Disconnected),
        U::Disconnected
    );
}

#[test]
fn status_availability_is_bounded_to_transferable_states_and_buffer_size() {
    assert_eq!(
        status(AudioPcmState::Running, 64).bounded_available_frames(),
        Some(64)
    );
    assert_eq!(
        status(AudioPcmState::Prepared, 0).bounded_available_frames(),
        Some(0)
    );
    assert_eq!(
        status(AudioPcmState::Draining, BUFFER as u64).bounded_available_frames(),
        Some(BUFFER)
    );
    assert_eq!(
        status(AudioPcmState::Running, BUFFER as u64 + 1).bounded_available_frames(),
        None
    );
    for state in [
        AudioPcmState::Xrun,
        AudioPcmState::Suspended,
        AudioPcmState::Setup,
        AudioPcmState::Unknown(42),
    ] {
        assert_eq!(
            status(state, 1).bounded_available_frames(),
            None,
            "{state:?}"
        );
    }
    assert_eq!(
        status(AudioPcmState::Running, 0).delay_frames,
        -3,
        "negative delay is kept"
    );
}
