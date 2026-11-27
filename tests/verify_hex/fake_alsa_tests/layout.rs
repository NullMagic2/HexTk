//! Module: hex_toolkit.tests.verify_hex.fake_alsa_tests.layout
//! Purpose: Prove the fake's asound.h layouts, request numbers and HW_REFINE/HW_PARAMS engine.
//! Created: 2026-11-25
//! Architecture: Compares the fake's independently derived records with the sizes asound.h
//! implies and the numbers the library sends, then drives refinement through the real
//! AudioPcmDevice and HW_PARAMS directly through a node to check the kernel's choose order.

use crate::fake_alsa::abi::*;
use crate::fake_alsa::call_names;
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::hw_params::{
    CHOOSE_ORDER, HwParams, Interval, Mask, PARAM_ACCESS, PARAM_BUFFER_SIZE, PARAM_CHANNELS,
    PARAM_FORMAT, PARAM_FRAME_BITS, PARAM_PERIOD_SIZE, PARAM_PERIOD_TIME, PARAM_RATE,
    PARAM_SAMPLE_BITS,
};
use crate::fake_alsa::{FakeCard, FakePcmSpec};
use crate::hex_fake_support::{CARD, OTHER_RATE, RATE, endpoint, request, standard_card};
use hex_toolkit::{
    AUDIO_CONTROL_EVENT_RECORD_BYTES, AUDIO_CONTROL_ID_NAME_BYTES,
    AUDIO_PCM_SOFTWARE_RESERVED_BYTES, AudioPcmAccess, AudioPcmCharacterNode, AudioPcmDirection,
    AudioPcmError, AudioPcmFormat, AudioPcmIntervalParameter, AudioPcmMaskParameter,
    AudioPcmNativeInterval, AudioPcmNativeMask, AudioPcmRefineRequest, MAX_AUDIO_CONTROL_TLV_BYTES,
};

/// Request numbers the phase-1 seam report lists for the library's calls.
const SEAM_NUMBERS: [(u32, u32); 30] = [
    (PCM_PVERSION, 0x8004_4100),
    (PCM_INFO, 0x8120_4101),
    (PCM_HW_REFINE, 0xC260_4110),
    (PCM_HW_PARAMS, 0xC260_4111),
    (PCM_SW_PARAMS, 0xC088_4113),
    (PCM_STATUS, 0x8098_4120),
    (PCM_DELAY, 0x8008_4121),
    (PCM_SYNC_PTR, 0xC088_4123),
    (PCM_STATUS_EXT, 0xC098_4124),
    (PCM_CHANNEL_INFO, 0x8018_4132),
    (PCM_PREPARE, 0x4140),
    (PCM_RESET, 0x4141),
    (PCM_START, 0x4142),
    (PCM_DROP, 0x4143),
    (PCM_DRAIN, 0x4144),
    (PCM_PAUSE, 0x4004_4145),
    (PCM_REWIND, 0x4008_4146),
    (PCM_RESUME, 0x4147),
    (PCM_FORWARD, 0x4008_4149),
    (CTL_PVERSION, 0x8004_5500),
    (CTL_CARD_INFO, 0x8178_5501),
    (CTL_ELEM_LIST, 0xC050_5510),
    (CTL_ELEM_INFO, 0xC110_5511),
    (CTL_ELEM_READ, 0xC4C8_5512),
    (CTL_ELEM_WRITE, 0xC4C8_5513),
    (CTL_ELEM_LOCK, 0x4040_5514),
    (CTL_ELEM_UNLOCK, 0x4040_5515),
    (CTL_SUBSCRIBE_EVENTS, 0xC004_5516),
    (CTL_PCM_NEXT_DEVICE, 0x8004_5530),
    (CTL_PCM_INFO, 0xC120_5531),
];
const TLV_READ_NUMBER: u32 = 0xC008_551A;
/// Record totals and field offsets asound.h implies on x86-64 LP64.
const SIZES: [(usize, usize); 12] = [
    (PCM_INFO_BYTES, 288),
    (HW_PARAMS_BYTES, 608),
    (SW_PARAMS_BYTES, 136),
    (STATUS_BYTES, 152),
    (SYNC_PTR_BYTES, 136),
    (CHANNEL_INFO_BYTES, 24),
    (ELEM_ID_BYTES, 64),
    (CARD_INFO_BYTES, 376),
    (ELEM_LIST_BYTES, 80),
    (ELEM_INFO_BYTES, 272),
    (ELEM_VALUE_BYTES, 1_224),
    (EVENT_BYTES, 72),
];
const OFFSETS: [(usize, usize); 8] = [
    (HW_INFO, 520),
    (HW_FIFO_SIZE, 536),
    (STATUS_SUSPENDED_STATE, 88),
    (STATUS_AUDIO_TSTAMP, 96),
    (STATUS_ACCURACY, 128),
    (SW_BOUNDARY, 64),
    (INFO_VALUE, 80),
    (VALUE_DATA, 72),
];
const PCM_FORMATS_OFFERED: [u32; 3] = [PCM_FORMAT_S16_LE, PCM_FORMAT_S32_LE, PCM_FORMAT_FLOAT_LE];
const FLOAT_BITS: u32 = 32;
const STEREO_FLOAT_FRAME_BITS: u32 = 64;
const UNSUPPORTED_RATE: u32 = 47_000;
/// The choose test's endpoint: S16 mono minimum, periods up to 1024, so the max buffer is 1024.
const CHOSEN_BUFFER: u32 = 1_024;
const CHOSEN_PERIOD: u32 = 1;
const CHOSEN_CHANNELS: u32 = 1;

#[test]
fn records_and_request_numbers_match_asound_h_and_the_seam() {
    for (derived, expected) in SIZES {
        assert_eq!(derived, expected);
    }
    for (derived, expected) in OFFSETS {
        assert_eq!(derived, expected);
    }
    for (command, number) in SEAM_NUMBERS {
        assert_eq!(command, number, "request number {number:#x}");
    }
    assert_eq!(CTL_TLV_READ, TLV_READ_NUMBER);
    assert_eq!(ioc_size(CTL_TLV_READ), TLV_HEADER_BYTES);
    assert_eq!(ioc_size(PCM_HW_PARAMS), HW_PARAMS_BYTES);
    assert_eq!(EVENT_BYTES, AUDIO_CONTROL_EVENT_RECORD_BYTES);
    assert_eq!(ELEM_ID_NAME_BYTES, AUDIO_CONTROL_ID_NAME_BYTES);
    assert_eq!(
        SW_PARAMS_BYTES - SW_TSTAMP_TYPE - INT_BYTES,
        AUDIO_PCM_SOFTWARE_RESERVED_BYTES
    );
    assert_eq!(MAX_AUDIO_CONTROL_TLV_BYTES, 4_096);
    assert_eq!(PCM_PROTOCOL, protocol_version(2, 0, 18));
    assert_eq!(CONTROL_PROTOCOL, protocol_version(2, 0, 9));
}

#[test]
fn library_refinement_receives_kernel_consistent_intervals_and_masks() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let mut device = pcm.open_device().expect("fake PCM opens");
    let broad = device
        .refine_capabilities(AudioPcmRefineRequest::new(endpoint(
            AudioPcmDirection::Playback,
        )))
        .expect("broad refinement");
    let parameters = broad.parameters;
    let formats = parameters.mask(AudioPcmMaskParameter::Format);
    for format in 0..=PCM_FORMAT_LAST {
        assert_eq!(
            formats.contains(format),
            PCM_FORMATS_OFFERED.contains(&format),
            "format {format}"
        );
    }
    let access = parameters.mask(AudioPcmMaskParameter::Access);
    assert!(
        access.contains(PCM_ACCESS_RW_INTERLEAVED) && access.contains(PCM_ACCESS_MMAP_INTERLEAVED)
    );
    let interval = |parameter| parameters.interval(parameter);
    assert_eq!(
        interval(AudioPcmIntervalParameter::SampleBits),
        AudioPcmNativeInterval::from_raw(16, 32, INTERVAL_INTEGER)
    );
    assert_eq!(
        interval(AudioPcmIntervalParameter::FrameBits),
        AudioPcmNativeInterval::from_raw(16, 64, INTERVAL_INTEGER)
    );
    assert_eq!(
        interval(AudioPcmIntervalParameter::Channels),
        AudioPcmNativeInterval::from_raw(1, 2, INTERVAL_INTEGER)
    );
    let rate = interval(AudioPcmIntervalParameter::Rate);
    assert_eq!((rate.minimum(), rate.maximum()), (OTHER_RATE, RATE));
    assert!(interval(AudioPcmIntervalParameter::PeriodSize).integer());
    assert_eq!(
        (
            broad.rate_numerator,
            broad.rate_denominator,
            broad.significant_bits
        ),
        (0, 0, 0)
    );
    assert_eq!(
        broad.requested_parameter_mask, 0,
        "the kernel clears rmask after refining"
    );
    assert_ne!(broad.changed_parameter_mask, 0);

    let mut narrow = AudioPcmRefineRequest::new(endpoint(AudioPcmDirection::Playback));
    narrow.parameters.set_mask(
        AudioPcmMaskParameter::Format,
        AudioPcmNativeMask::single(PCM_FORMAT_FLOAT_LE).unwrap(),
    );
    narrow.parameters.set_interval(
        AudioPcmIntervalParameter::Channels,
        AudioPcmNativeInterval::exact_integer(2),
    );
    narrow.parameters.set_interval(
        AudioPcmIntervalParameter::Rate,
        AudioPcmNativeInterval::exact_integer(OTHER_RATE),
    );
    let narrowed = device
        .refine_capabilities(narrow)
        .expect("narrow refinement");
    let narrow_parameters = narrowed.parameters;
    assert_eq!(
        narrow_parameters
            .interval(AudioPcmIntervalParameter::SampleBits)
            .exact_integer_value(),
        Some(FLOAT_BITS)
    );
    assert_eq!(
        narrow_parameters
            .interval(AudioPcmIntervalParameter::FrameBits)
            .exact_integer_value(),
        Some(STEREO_FLOAT_FRAME_BITS)
    );
    assert_eq!(
        (narrowed.rate_numerator, narrowed.rate_denominator),
        (OTHER_RATE, 1)
    );
    assert_eq!(narrowed.significant_bits, FLOAT_BITS);
    let period_time = narrow_parameters.interval(AudioPcmIntervalParameter::PeriodTime);
    assert!(!period_time.integer() && period_time.minimum() < period_time.maximum());

    let mut impossible = AudioPcmRefineRequest::new(endpoint(AudioPcmDirection::Playback));
    impossible.parameters.set_interval(
        AudioPcmIntervalParameter::Rate,
        AudioPcmNativeInterval::exact_integer(UNSUPPORTED_RATE),
    );
    let Err(AudioPcmError::CapabilityQueryRejected { source }) =
        device.refine_capabilities(impossible)
    else {
        panic!("a rate outside the rate list empties the interval");
    };
    assert_eq!(source.raw_os_error(), Some(EINVAL));
    assert_eq!(
        call_names(&pcm.calls()),
        ["PVERSION", "INFO", "HW_REFINE", "HW_REFINE", "HW_REFINE"]
    );
    assert_clean_process();
}

fn any_record() -> Vec<u8> {
    let mut record = vec![0; HW_PARAMS_BYTES];
    let mut params = HwParams::decode(&record);
    params.masks = [Mask::ANY; MASK_COUNT];
    params.intervals = [Interval::ANY; INTERVAL_COUNT];
    params.encode(&mut record);
    record
}

#[test]
fn hw_params_chooses_in_kernel_order_with_the_last_buffer_size() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let mut node = pcm.open_node().expect("node");
    let mut record = any_record();
    node.ioctl(PCM_HW_PARAMS, &mut record)
        .expect("HW_PARAMS on a fresh substream");
    let params = HwParams::decode(&record);
    assert_eq!(
        params.masks[PARAM_ACCESS].single_value(),
        Some(PCM_ACCESS_MMAP_INTERLEAVED)
    );
    assert_eq!(
        params.masks[PARAM_FORMAT].single_value(),
        Some(PCM_FORMAT_S16_LE)
    );
    for (parameter, expected) in [
        (PARAM_SAMPLE_BITS, 16),
        (PARAM_CHANNELS, CHOSEN_CHANNELS),
        (PARAM_RATE, OTHER_RATE),
        (PARAM_PERIOD_SIZE, CHOSEN_PERIOD),
        (PARAM_BUFFER_SIZE, CHOSEN_BUFFER),
        (PARAM_FRAME_BITS, 16),
    ] {
        let interval = params.interval(parameter);
        assert!(interval.single(), "parameter {parameter} is single");
        assert_eq!(interval.value(), expected, "parameter {parameter}");
    }
    assert!(params.interval(PARAM_PERIOD_TIME).single());
    assert_eq!(CHOOSE_ORDER[6], PARAM_BUFFER_SIZE);
    assert_eq!(
        (params.rate_num, params.rate_den, params.rmask),
        (OTHER_RATE, 1, 0)
    );
    assert_eq!(pcm.pointers().0, PCM_STATE_SETUP);
    let mut again = any_record();
    node.ioctl(PCM_PREPARE, &mut []).expect("prepare");
    node.ioctl(PCM_HW_PARAMS, &mut again)
        .expect("HW_PARAMS is allowed in PREPARED");
    node.ioctl(PCM_PREPARE, &mut []).expect("prepare");
    let sample = [0u8; 2];
    node.write_interleaved(&sample, 1).expect("one frame");
    assert_eq!(
        pcm.pointers().0,
        PCM_STATE_RUNNING,
        "HW_PARAMS defaults start_threshold to one frame"
    );
    let error = node
        .ioctl(PCM_HW_PARAMS, &mut again)
        .expect_err("HW_PARAMS refused while running");
    assert_eq!(error.raw_os_error(), Some(EBADFD));
    drop(node);
    assert!(!pcm.is_open());
    assert_clean_process();
}

/// A narrow endpoint: S32_LE stereo at 48 kHz, RW interleaved only, 2048..8192-byte periods,
/// 2..4 periods, 8..96 kHz, at most 16 KiB of buffer, a 256-byte FIFO, 24 significant bits.
const LIMITED_PERIOD_BYTES: (u32, u32) = (2_048, 8_192);
const LIMITED_PERIODS: (u32, u32) = (2, 4);
const LIMITED_BUFFER_BYTES: u32 = 16_384;
const LIMITED_FIFO_BYTES: u64 = 256;
const LIMITED_SIGNIFICANT_BITS: u32 = 24;
const STEREO_S32_FRAME_BYTES: u32 = 8;
const OLD_PATCH: u32 = 10;
const CONTINUOUS_RATES: (u32, u32) = (8_000, 96_000);
const SMALL_PERIOD: usize = 128;

fn limited_spec() -> FakePcmSpec {
    FakePcmSpec::new(0, AudioPcmDirection::Playback)
        .formats(&[AudioPcmFormat::Signed32Le])
        .access(&[AudioPcmAccess::RwInterleaved])
        .channels(2, 2)
        .rate_range(CONTINUOUS_RATES.0, CONTINUOUS_RATES.1)
        .period_bytes(LIMITED_PERIOD_BYTES.0, LIMITED_PERIOD_BYTES.1)
        .periods(LIMITED_PERIODS.0, LIMITED_PERIODS.1)
        .buffer_bytes_max(LIMITED_BUFFER_BYTES)
        .fifo_bytes(LIMITED_FIFO_BYTES)
        .significant_bits(LIMITED_SIGNIFICANT_BITS)
}

#[test]
fn declared_limits_shape_refinement_configuration_and_protocol_gates() {
    let old = FakeCard::new(CARD)
        .with_pcm(limited_spec().protocol(protocol_version(2, 0, OLD_PATCH)))
        .build();
    let pcm = old.pcm(0, AudioPcmDirection::Playback);
    let mut device = pcm.open_device().unwrap();
    assert_eq!(u32::from(device.protocol().patch), OLD_PATCH);
    let caps = device
        .refine_capabilities(AudioPcmRefineRequest::new(endpoint(
            AudioPcmDirection::Playback,
        )))
        .unwrap();
    let interval = |parameter| caps.parameters.interval(parameter);
    let period = interval(AudioPcmIntervalParameter::PeriodSize);
    assert_eq!(
        (period.minimum(), period.maximum()),
        (
            LIMITED_PERIOD_BYTES.0 / STEREO_S32_FRAME_BYTES,
            LIMITED_PERIOD_BYTES.1 / STEREO_S32_FRAME_BYTES
        )
    );
    let rate = interval(AudioPcmIntervalParameter::Rate);
    assert_eq!((rate.minimum(), rate.maximum()), CONTINUOUS_RATES);
    let periods = interval(AudioPcmIntervalParameter::Periods);
    assert_eq!((periods.minimum(), periods.maximum()), LIMITED_PERIODS);
    assert_eq!(
        interval(AudioPcmIntervalParameter::BufferSize).maximum(),
        LIMITED_BUFFER_BYTES / STEREO_S32_FRAME_BYTES
    );
    let access = caps.parameters.mask(AudioPcmMaskParameter::Access);
    assert!(
        access.contains(PCM_ACCESS_RW_INTERLEAVED) && !access.contains(PCM_ACCESS_MMAP_INTERLEAVED)
    );
    let mut stream = device
        .configure(request(AudioPcmFormat::Signed32Le))
        .expect("fits every limit");
    assert_eq!(stream.config().significant_bits, LIMITED_SIGNIFICANT_BITS);
    assert_eq!(
        stream.config().fifo_frames,
        LIMITED_FIFO_BYTES / u64::from(STEREO_S32_FRAME_BYTES)
    );
    assert!(matches!(
        stream.status(),
        Err(AudioPcmError::UnsupportedStatusProtocol)
    ));
    assert!(
        !call_names(&pcm.calls()).contains(&"STATUS"),
        "the protocol gate sends nothing"
    );
    drop(stream);

    let current = FakeCard::new(CARD).with_pcm(limited_spec()).build();
    let current_pcm = current.pcm(0, AudioPcmDirection::Playback);
    let mapped = current_pcm.open_device().unwrap().configure_with_access(
        request(AudioPcmFormat::Signed32Le),
        AudioPcmAccess::MmapInterleaved,
    );
    let Err(AudioPcmError::ConfigurationRejected { operation, source }) = mapped else {
        panic!("mmap access is not offered");
    };
    assert_eq!(
        (operation, source.raw_os_error()),
        ("refine exact PCM hardware parameters", Some(EINVAL))
    );
    let mut small = request(AudioPcmFormat::Signed32Le);
    small.period_frames = SMALL_PERIOD;
    assert!(
        matches!(
            current_pcm.open_device().unwrap().configure(small),
            Err(AudioPcmError::ConfigurationRejected { .. })
        ),
        "a period below the minimum period bytes is refused"
    );
    assert_clean_process();
}
