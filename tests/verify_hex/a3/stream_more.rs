//! Module: hex_toolkit.tests.verify_hex.a3.stream_more
//! Purpose: Prove the remaining AudioPcmStream native operations on fake nodes: pointer reset
//! and moves, software thresholds, pointer queries, channel layouts, literal S32/S24 transfers,
//! non-interleaved access and HW_REFINE capability snapshots.
//! Created: 2026-11-25
//! Architecture: Like the stream group: real devices on FakePcm nodes, exact call sequences from
//! the fake's log, effects read back from the fake's pointers and byte logs, reply corruption
//! injected to reach the malformed-copyback refusals.

use crate::fake_alsa::abi::{
    CHANNEL_INFO_CHANNEL, EINVAL, EPIPE, PCM_CHANNEL_INFO, PCM_FORWARD, PCM_HW_REFINE,
    PCM_INFO_INTERLEAVED, PCM_INFO_MMAP, PCM_INFO_MMAP_VALID, PCM_INFO_NO_REWINDS,
    PCM_INFO_NONINTERLEAVED, PCM_INFO_PAUSE, PCM_INFO_RESUME, PCM_RESET, PCM_REWIND, PCM_SW_PARAMS,
    PCM_SYNC_PTR, SW_AVAIL_MIN, SYNC_HW_PTR, put_u32, put_u64,
};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeFault, FakePcm, FakeRepeat, call_names};
use crate::hex_a3_support::{
    ALL_FORMATS, BUFFER, CHANNELS, DEVICE, PERIOD, RATE, card_with, endpoint, float_bytes, floats,
    i32_bytes, i32s, pcm, signal, spec, stream,
};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmDirection, AudioPcmError, AudioPcmFormat, AudioPcmIntervalParameter,
    AudioPcmMaskParameter, AudioPcmNativeMask, AudioPcmPointerMoveKind, AudioPcmPointerQuery,
    AudioPcmRefineRequest, AudioPcmSoftwareThresholds, AudioPcmState, AudioPcmStream,
    AudioPcmThreshold, AudioPcmTransfer,
};

const BOUNDARY: u64 = 1 << 62;
const REWIND_REQUEST: usize = 100;
const LOW_AVAIL_MIN: usize = 32;
const FLOAT_BITS: u32 = 32;
const PADDED_WORDS: [i32; 4] = [0x7f12_3456, -0x0012_3456, 0x0000_0001, 0x5a80_0000];
const PACKED: [[u8; 3]; 4] = [
    [0x56, 0x34, 0x12],
    [0xaa, 0xcb, 0xed],
    [1, 0, 0],
    [0, 0, 0x80],
];

fn frames(count: usize) -> AudioPcmTransfer {
    AudioPcmTransfer::Frames {
        frames: count,
        requested_frames: count,
    }
}

fn names_after(pcm: &FakePcm, mark: usize) -> Vec<&'static str> {
    call_names(&pcm.calls()).split_off(mark)
}

fn float_stream(pcm: &FakePcm) -> AudioPcmStream {
    stream(pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved)
}

fn running_playback(pcm: &FakePcm, queued: usize) -> AudioPcmStream {
    let mut stream = float_stream(pcm);
    stream.prepare().unwrap();
    stream.write_f32(&signal(queued, 0)).unwrap();
    stream.start().unwrap();
    stream
}

fn huge_count(record: &mut [u8]) {
    put_u64(record, 0, u64::MAX);
}

fn widened_avail_min(record: &mut [u8]) {
    put_u64(record, SW_AVAIL_MIN, 1);
}

fn hardware_pointer_at_boundary(record: &mut [u8]) {
    put_u64(record, SYNC_HW_PTR, BOUNDARY);
}

fn other_channel(record: &mut [u8]) {
    put_u32(record, CHANNEL_INFO_CHANNEL, 1);
}

fn every_format(record: &mut [u8]) {
    let mask_offset = crate::fake_alsa::abi::HW_MASKS + crate::fake_alsa::abi::MASK_BYTES;
    record[mask_offset..mask_offset + crate::fake_alsa::abi::MASK_BYTES].fill(u8::MAX);
}

#[test]
fn reset_runs_one_command_after_a_state_preflight_on_the_same_descriptor() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    let mark = pcm.calls().len();
    assert!(matches!(
        stream.reset_position(),
        Err(AudioPcmError::InvalidState {
            state: AudioPcmState::Setup,
            ..
        })
    ));
    assert_eq!(names_after(&pcm, mark), ["STATUS"], "refused before RESET");
    stream.prepare().unwrap();
    stream.write_f32(&signal(2 * PERIOD, 0)).unwrap();
    stream.start().unwrap();
    pcm.advance(PERIOD as u64);
    let mark = pcm.calls().len();
    stream.reset_position().unwrap();
    assert_eq!(names_after(&pcm, mark), ["STATUS", "RESET"]);
    let (state, hw, appl, avail) = pcm.pointers();
    assert_eq!(
        (hw, appl, avail),
        (PERIOD as u64, PERIOD as u64, BUFFER as u64)
    );
    assert_eq!(
        state,
        crate::fake_alsa::abi::PCM_STATE_RUNNING,
        "reset keeps the state"
    );
    pcm.suspend().unwrap();
    stream.reset_position().unwrap();
    pcm.inject(PCM_RESET, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    assert!(matches!(
        stream.reset_position(),
        Err(AudioPcmError::CommandIndeterminate { source, .. }) if source.raw_os_error() == Some(EINVAL)
    ));
    stream.resume().unwrap();
    pcm.force_xrun().unwrap();
    assert!(matches!(
        stream.reset_position(),
        Err(AudioPcmError::InvalidState {
            state: AudioPcmState::Xrun,
            ..
        })
    ));
    let resets = pcm
        .calls()
        .iter()
        .filter(|call| call.command == PCM_RESET)
        .count();
    assert_eq!(resets, 3, "at most one RESET per accepted call");
    assert_clean_process();
}

#[test]
fn pointer_moves_validate_direction_and_bounds_then_dispatch_one_literal_command() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    let mark = pcm.calls().len();
    for (kind, count) in [
        (AudioPcmPointerMoveKind::RewindPlayback, 0),
        (AudioPcmPointerMoveKind::RewindPlayback, BUFFER + 1),
    ] {
        assert!(matches!(
            stream.move_application_pointer(kind, count),
            Err(AudioPcmError::InvalidBuffer)
        ));
    }
    assert!(matches!(
        stream.move_application_pointer(AudioPcmPointerMoveKind::SkipCapture, PERIOD),
        Err(AudioPcmError::WrongDirection)
    ));
    assert!(pcm.calls().len() == mark, "pure refusals call nothing");
    assert!(matches!(
        stream.move_application_pointer(AudioPcmPointerMoveKind::RewindPlayback, PERIOD),
        Err(AudioPcmError::InvalidState {
            state: AudioPcmState::Setup,
            ..
        })
    ));
    stream.prepare().unwrap();
    stream.write_f32(&signal(2 * PERIOD, 0)).unwrap();
    stream.start().unwrap();
    pcm.advance(PERIOD as u64);
    let mark = pcm.calls().len();
    assert_eq!(
        stream
            .move_application_pointer(AudioPcmPointerMoveKind::RewindPlayback, REWIND_REQUEST)
            .unwrap(),
        PERIOD,
        "bounded by queued frames"
    );
    assert_eq!(names_after(&pcm, mark), ["STATUS", "REWIND"]);
    let (_, hw, appl, _) = pcm.pointers();
    assert_eq!(hw, appl, "the queued suffix was withdrawn");
    stream.write_f32(&signal(PERIOD, 0)).unwrap();
    pcm.inject(PCM_REWIND, FakeFault::Corrupt(huge_count), FakeRepeat::Once);
    assert!(matches!(
        stream.move_application_pointer(AudioPcmPointerMoveKind::RewindPlayback, PERIOD),
        Err(AudioPcmError::MalformedResponse)
    ));
    pcm.inject(PCM_REWIND, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    assert!(matches!(
        stream.move_application_pointer(AudioPcmPointerMoveKind::RewindPlayback, PERIOD),
        Err(AudioPcmError::CommandIndeterminate { .. })
    ));
    drop(stream);
    let fixed = card_with(spec(AudioPcmDirection::Playback).info(
        PCM_INFO_MMAP
            | PCM_INFO_MMAP_VALID
            | PCM_INFO_INTERLEAVED
            | PCM_INFO_NONINTERLEAVED
            | PCM_INFO_PAUSE
            | PCM_INFO_RESUME
            | PCM_INFO_NO_REWINDS,
    ))
    .pcm(DEVICE, AudioPcmDirection::Playback);
    let mut stream = running_playback(&fixed, 2 * PERIOD);
    assert_eq!(
        stream
            .move_application_pointer(AudioPcmPointerMoveKind::RewindPlayback, PERIOD)
            .unwrap(),
        0,
        "a no-rewind driver moves nothing"
    );
    drop(stream);
    let capture = crate::hex_a3_support::pcm(AudioPcmDirection::Capture);
    let mut stream = float_stream(&capture);
    stream.prepare().unwrap();
    stream.start().unwrap();
    capture.advance(PERIOD as u64);
    assert_eq!(
        stream
            .move_application_pointer(AudioPcmPointerMoveKind::SkipCapture, REWIND_REQUEST)
            .unwrap(),
        PERIOD
    );
    assert_eq!(capture.pointers().3, 0, "unread frames discarded");
    assert_eq!(
        capture
            .calls()
            .iter()
            .filter(|call| call.command == PCM_FORWARD)
            .count(),
        1
    );
    assert_clean_process();
}

#[test]
fn software_thresholds_replace_policy_with_an_exact_echo_and_explicit_failures() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    stream.prepare().unwrap();
    let mark = pcm.calls().len();
    for invalid in [
        AudioPcmSoftwareThresholds {
            avail_min_frames: 0,
            start_threshold: AudioPcmThreshold::Frames(PERIOD),
            stop_threshold: AudioPcmThreshold::PointerBoundary,
        },
        AudioPcmSoftwareThresholds {
            avail_min_frames: PERIOD,
            start_threshold: AudioPcmThreshold::Frames(BUFFER + 1),
            stop_threshold: AudioPcmThreshold::PointerBoundary,
        },
    ] {
        assert!(matches!(
            stream.set_software_thresholds(invalid),
            Err(AudioPcmError::InvalidSoftwareThresholds)
        ));
    }
    assert_eq!(pcm.calls().len(), mark);
    let policy = AudioPcmSoftwareThresholds {
        avail_min_frames: LOW_AVAIL_MIN,
        start_threshold: AudioPcmThreshold::Frames(PERIOD),
        stop_threshold: AudioPcmThreshold::PointerBoundary,
    };
    stream.set_software_thresholds(policy).unwrap();
    assert_eq!(names_after(&pcm, mark), ["STATUS", "SW_PARAMS"]);
    let software = stream.software_parameters().unwrap();
    assert_eq!(
        (
            software.avail_min_frames,
            software.start_threshold_frames,
            software.stop_threshold_frames,
            software.pointer_boundary_frames
        ),
        (LOW_AVAIL_MIN as u64, PERIOD as u64, BOUNDARY, BOUNDARY)
    );
    assert_eq!(
        stream.config().start_threshold_frames,
        BOUNDARY,
        "config keeps the setup"
    );
    stream.write_f32(&signal(PERIOD, 0)).unwrap();
    assert_eq!(
        stream.status().unwrap().state,
        AudioPcmState::Running,
        "threshold start"
    );
    pcm.advance(2 * BUFFER as u64);
    assert_eq!(
        stream.status().unwrap().state,
        AudioPcmState::Running,
        "no xrun stop"
    );
    pcm.inject(
        PCM_SW_PARAMS,
        FakeFault::Corrupt(widened_avail_min),
        FakeRepeat::Once,
    );
    assert!(matches!(
        stream.set_software_thresholds(policy),
        Err(AudioPcmError::MalformedResponse)
    ));
    assert!(
        stream.software_parameters().is_none(),
        "an unconfirmed echo is not kept"
    );
    pcm.inject(PCM_SW_PARAMS, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    assert!(matches!(
        stream.set_software_thresholds(policy),
        Err(AudioPcmError::CommandIndeterminate { source, .. }) if source.raw_os_error() == Some(EINVAL)
    ));
    assert!(stream.software_parameters().is_none());
    stream.set_software_thresholds(policy).unwrap();
    assert_eq!(
        stream.software_parameters().unwrap().avail_min_frames,
        LOW_AVAIL_MIN as u64
    );
    assert_clean_process();
}

#[test]
fn pointer_queries_read_cached_or_refreshed_pointers_with_one_sync_call() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = running_playback(&pcm, 2 * PERIOD);
    pcm.advance(PERIOD as u64);
    let mark = pcm.calls().len();
    let cached = stream.query_pointers(AudioPcmPointerQuery::Cached).unwrap();
    assert_eq!(names_after(&pcm, mark), ["SYNC_PTR"]);
    assert_eq!(cached.state, AudioPcmState::Running);
    assert_eq!(
        (
            cached.hardware_pointer_frames,
            cached.application_pointer_frames,
            cached.avail_min_frames,
            cached.pointer_boundary_frames
        ),
        (PERIOD as u64, 2 * PERIOD as u64, PERIOD as u64, BOUNDARY)
    );
    assert_eq!(cached.suspended_from, None);
    let refreshed = stream
        .query_pointers(AudioPcmPointerQuery::RefreshHardware)
        .unwrap();
    assert_eq!(refreshed.application_pointer_frames, 2 * PERIOD as u64);
    assert_eq!(pcm.pointers().2, 2 * PERIOD as u64, "no pointer is written");
    pcm.force_xrun().unwrap();
    assert_eq!(
        stream
            .query_pointers(AudioPcmPointerQuery::Cached)
            .unwrap()
            .state,
        AudioPcmState::Xrun
    );
    assert!(matches!(
        stream.query_pointers(AudioPcmPointerQuery::RefreshHardware),
        Err(AudioPcmError::Io { source, .. }) if source.raw_os_error() == Some(EPIPE)
    ));
    stream.prepare().unwrap();
    pcm.suspend().unwrap();
    let suspended = stream.query_pointers(AudioPcmPointerQuery::Cached).unwrap();
    assert_eq!(suspended.suspended_from, Some(AudioPcmState::Prepared));
    pcm.inject(
        PCM_SYNC_PTR,
        FakeFault::Corrupt(hardware_pointer_at_boundary),
        FakeRepeat::Once,
    );
    assert!(matches!(
        stream.query_pointers(AudioPcmPointerQuery::Cached),
        Err(AudioPcmError::MalformedResponse)
    ));
    let syncs = pcm
        .calls()
        .iter()
        .filter(|call| call.command == PCM_SYNC_PTR)
        .count();
    assert_eq!(syncs, 6);
    assert_clean_process();
}

#[test]
fn channel_layouts_return_literal_records_for_each_access_and_reject_bad_channels() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    let mark = pcm.calls().len();
    let layout = stream.channel_layout(1).unwrap();
    assert_eq!(names_after(&pcm, mark), ["CHANNEL_INFO"]);
    assert_eq!(
        (
            layout.channel,
            layout.alignment_padding,
            layout.offset_bytes
        ),
        (1, 0, 0)
    );
    assert_eq!(
        (layout.first_sample_bits, layout.step_bits),
        (FLOAT_BITS, CHANNELS as u32 * FLOAT_BITS)
    );
    assert!(matches!(
        stream.channel_layout(CHANNELS as u32),
        Err(AudioPcmError::InvalidChannel)
    ));
    pcm.inject(
        PCM_CHANNEL_INFO,
        FakeFault::Corrupt(other_channel),
        FakeRepeat::Once,
    );
    assert!(matches!(
        stream.channel_layout(0),
        Err(AudioPcmError::MalformedResponse)
    ));
    pcm.inject(PCM_CHANNEL_INFO, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    assert!(matches!(
        stream.channel_layout(0),
        Err(AudioPcmError::Io { .. })
    ));
    assert_eq!(
        stream.config().access,
        AudioPcmAccess::RwInterleaved,
        "no reconfiguration"
    );
    drop(stream);
    let mut planar = stream_with(&pcm, AudioPcmAccess::RwNonInterleaved);
    let layout = planar.channel_layout(1).unwrap();
    assert_eq!(
        (
            layout.offset_bytes,
            layout.first_sample_bits,
            layout.step_bits
        ),
        (0, BUFFER as u32 * FLOAT_BITS, FLOAT_BITS)
    );
    drop(planar);
    let unmappable = card_with(spec(AudioPcmDirection::Playback).info(PCM_INFO_INTERLEAVED))
        .pcm(DEVICE, AudioPcmDirection::Playback);
    let mut stream = float_stream(&unmappable);
    let layout = stream.channel_layout(0).unwrap();
    assert_eq!(
        (
            layout.offset_bytes,
            layout.first_sample_bits,
            layout.step_bits
        ),
        (-1, 0, 0),
        "an unmappable driver record is kept literally"
    );
    assert!(!call_names(&unmappable.calls()).contains(&"STATUS"));
    assert_clean_process();
}

fn stream_with(pcm: &FakePcm, access: AudioPcmAccess) -> AudioPcmStream {
    stream(pcm, AudioPcmFormat::FloatLe, access)
}

#[test]
fn signed32_and_both_24_bit_layouts_transfer_literal_words_without_conversion() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut s32 = stream(
        &pcm,
        AudioPcmFormat::Signed32Le,
        AudioPcmAccess::RwInterleaved,
    );
    s32.prepare().unwrap();
    let words = [i32::MAX, i32::MIN, 1, -1];
    assert_eq!(s32.write_i32(&words).unwrap(), frames(2));
    assert_eq!(i32s(&pcm.written()), words);
    assert!(matches!(
        s32.write_i32(&words[..3]),
        Err(AudioPcmError::InvalidBuffer)
    ));
    assert!(matches!(
        s32.write_s24_3le(&PACKED),
        Err(AudioPcmError::WrongFormat)
    ));
    drop(s32);
    let mut padded = stream(
        &pcm,
        AudioPcmFormat::Signed24Le,
        AudioPcmAccess::RwInterleaved,
    );
    padded.prepare().unwrap();
    let mark = pcm.written().len();
    assert_eq!(padded.write_s24_le(&PADDED_WORDS).unwrap(), frames(2));
    assert_eq!(
        pcm.written()[mark..],
        i32_bytes(&PADDED_WORDS),
        "opaque upper bytes pass unchanged"
    );
    drop(padded);
    let mut packed = stream(
        &pcm,
        AudioPcmFormat::Signed24PackedLe,
        AudioPcmAccess::RwInterleaved,
    );
    packed.prepare().unwrap();
    let mark = pcm.written().len();
    assert_eq!(packed.write_s24_3le(&PACKED).unwrap(), frames(2));
    let flat: Vec<u8> = PACKED.iter().flatten().copied().collect();
    assert_eq!(pcm.written()[mark..], flat);
    assert!(matches!(
        packed.write_i32(&words),
        Err(AudioPcmError::WrongFormat)
    ));
    drop(packed);
    let capture = crate::hex_a3_support::pcm(AudioPcmDirection::Capture);
    capture.push_capture(&i32_bytes(&words));
    capture.push_capture(&flat);
    let mut s32 = stream(
        &capture,
        AudioPcmFormat::Signed32Le,
        AudioPcmAccess::RwInterleaved,
    );
    s32.prepare().unwrap();
    s32.start().unwrap();
    capture.advance(2);
    let mut output = [0; 4];
    assert_eq!(s32.read_i32(&mut output).unwrap(), frames(2));
    assert_eq!(output, words);
    drop(s32);
    let mut packed = stream(
        &capture,
        AudioPcmFormat::Signed24PackedLe,
        AudioPcmAccess::RwInterleaved,
    );
    packed.prepare().unwrap();
    packed.start().unwrap();
    capture.advance(2);
    let mut output = [[0u8; 3]; 4];
    assert_eq!(packed.read_s24_3le(&mut output).unwrap(), frames(2));
    assert_eq!(output, PACKED, "packed bytes arrive unchanged");
    assert_clean_process();
}

#[test]
fn noninterleaved_access_is_negotiated_explicitly_and_planes_are_bounded() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = stream_with(&pcm, AudioPcmAccess::RwNonInterleaved);
    assert_eq!(stream.config().access, AudioPcmAccess::RwNonInterleaved);
    stream.prepare().unwrap();
    let mark = pcm.calls().len();
    let left = [0.5f32, -0.5, 0.25];
    let right = [0.125f32, -0.125, 0.0];
    assert!(matches!(
        stream.write_f32(&[0.0; 4]),
        Err(AudioPcmError::WrongAccess)
    ));
    assert!(matches!(
        stream.write_f32_planar(&[&left, &right[..2]]),
        Err(AudioPcmError::InvalidBuffer)
    ));
    assert!(matches!(
        stream.write_f32_planar(&[&left]),
        Err(AudioPcmError::InvalidBuffer)
    ));
    assert!(matches!(
        stream.write_f32_planar(&[&left, &[f32::NAN, 0.0, 0.0]]),
        Err(AudioPcmError::InvalidSamples)
    ));
    assert!(matches!(
        stream.write_i16_planar(&[&[0; 3], &[0; 3]]),
        Err(AudioPcmError::WrongFormat)
    ));
    assert_eq!(pcm.calls().len(), mark, "plane refusals dispatch nothing");
    assert_eq!(
        stream.write_f32_planar(&[&left, &right]).unwrap(),
        frames(3)
    );
    assert_eq!(names_after(&pcm, mark), ["WRITEN"]);
    assert_eq!(
        floats(&pcm.written()),
        [0.5, 0.125, -0.5, -0.125, 0.25, 0.0]
    );
    drop(stream);
    let capture = crate::hex_a3_support::pcm(AudioPcmDirection::Capture);
    let source = signal(PERIOD, 5);
    capture.push_capture(&float_bytes(&source));
    let mut stream = stream_with(&capture, AudioPcmAccess::RwNonInterleaved);
    stream.prepare().unwrap();
    stream.start().unwrap();
    capture.advance(PERIOD as u64);
    capture.inject(
        crate::fake_alsa::abi::PCM_READN,
        FakeFault::ShortTransfer(PERIOD / 2),
        FakeRepeat::Once,
    );
    let sentinel = 0.75;
    let mut planes = [vec![sentinel; PERIOD], vec![sentinel; PERIOD]];
    {
        let [left, right] = &mut planes;
        let mut views: [&mut [f32]; 2] = [left, right];
        assert_eq!(
            stream.read_f32_planar(&mut views).unwrap(),
            AudioPcmTransfer::Frames {
                frames: PERIOD / 2,
                requested_frames: PERIOD
            }
        );
    }
    for (channel, plane) in planes.iter().enumerate() {
        let expected: Vec<f32> = source
            .iter()
            .skip(channel)
            .step_by(CHANNELS)
            .take(PERIOD / 2)
            .copied()
            .collect();
        assert_eq!(plane[..PERIOD / 2], expected);
        assert!(
            plane[PERIOD / 2..].iter().all(|value| *value == sentinel),
            "suffix untouched"
        );
    }
    capture.force_xrun().unwrap();
    let [left, right] = &mut planes;
    let mut views: [&mut [f32]; 2] = [left, right];
    assert_eq!(
        stream.read_f32_planar(&mut views).unwrap(),
        AudioPcmTransfer::Xrun
    );
    stream.prepare().unwrap();
    stream.start().unwrap();
    capture.advance(PERIOD as u64);
    let [left, right] = &mut planes;
    let mut views: [&mut [f32]; 2] = [left, right];
    assert_eq!(
        stream.read_f32_planar(&mut views).unwrap(),
        frames(PERIOD),
        "explicit prepare recovers the planar stream"
    );
    assert_eq!(stream.config().access, AudioPcmAccess::RwNonInterleaved);
    drop(stream);
    assert!(!capture.is_open());
    assert_clean_process();
}

#[test]
fn capability_refinement_is_one_hw_refine_without_configuration_or_guessing() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut device = pcm.open_device().unwrap();
    let query = AudioPcmRefineRequest::new(endpoint(AudioPcmDirection::Playback));
    let mark = pcm.calls().len();
    let capabilities = device.refine_capabilities(query).unwrap();
    assert_eq!(names_after(&pcm, mark), ["HW_REFINE"]);
    assert_eq!(capabilities.request, query);
    assert_eq!(capabilities.subdevice, 0);
    let formats = capabilities.parameters.mask(AudioPcmMaskParameter::Format);
    assert!(
        ALL_FORMATS
            .iter()
            .all(|format| formats.contains(format.native_identity()))
    );
    assert!(!formats.contains(crate::fake_alsa::abi::PCM_FORMAT_S8));
    let access = capabilities.parameters.mask(AudioPcmMaskParameter::Access);
    assert!(access.contains(AudioPcmAccess::RwInterleaved.native_identity()));
    let rate = capabilities
        .parameters
        .interval(AudioPcmIntervalParameter::Rate);
    assert_eq!((rate.minimum(), rate.maximum()), (RATE, RATE));
    let channels = capabilities
        .parameters
        .interval(AudioPcmIntervalParameter::Channels);
    assert_eq!(
        (channels.minimum(), channels.maximum()),
        (1, CHANNELS as u32)
    );
    let mut narrowed = query;
    narrowed.parameters.set_mask(
        AudioPcmMaskParameter::Format,
        AudioPcmNativeMask::single(AudioPcmFormat::Signed16Le.native_identity()).unwrap(),
    );
    let narrow = device.refine_capabilities(narrowed).unwrap();
    assert_eq!(
        narrow
            .parameters
            .interval(AudioPcmIntervalParameter::SampleBits)
            .exact_integer_value(),
        Some(16)
    );
    let mut foreign = query;
    foreign.endpoint.device_index = DEVICE + 1;
    let mark = pcm.calls().len();
    assert!(matches!(
        device.refine_capabilities(foreign),
        Err(AudioPcmError::IdentityChanged)
    ));
    let mut empty = query;
    empty.parameters.set_mask(
        AudioPcmMaskParameter::Format,
        AudioPcmNativeMask::from_words([0; 8]),
    );
    assert!(matches!(
        device.refine_capabilities(empty),
        Err(AudioPcmError::InvalidCapabilityQuery)
    ));
    assert_eq!(pcm.calls().len(), mark, "refused queries reach no ioctl");
    pcm.inject(PCM_HW_REFINE, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    assert!(matches!(
        device.refine_capabilities(query),
        Err(AudioPcmError::CapabilityQueryRejected { source }) if source.raw_os_error() == Some(EINVAL)
    ));
    pcm.inject(
        PCM_HW_REFINE,
        FakeFault::Corrupt(every_format),
        FakeRepeat::Once,
    );
    assert!(
        matches!(
            device.refine_capabilities(narrowed),
            Err(AudioPcmError::MalformedResponse)
        ),
        "a widened mask is not a subset of the request"
    );
    assert!(
        !call_names(&pcm.calls()).contains(&"HW_PARAMS"),
        "nothing was configured"
    );
    let stream = device
        .configure(crate::hex_a3_support::request(AudioPcmFormat::FloatLe))
        .unwrap();
    assert_eq!(stream.config().format, AudioPcmFormat::FloatLe);
    assert_clean_process();
}
