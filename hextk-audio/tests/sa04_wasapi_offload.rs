//! Module: hextk_audio.tests.sa04_wasapi_offload
//! Purpose: Integration tests for SA04 Windows WASAPI Exclusive Mode,
//! Hardware DSP Offload, fallback telemetry, global toggles, and COM ABI layout.
//! Created: 2026-12-26
//! Architecture: Exercises hextk_audio::wasapi_offload using deterministic
//! MockWasapiBackend fixtures so all Windows offload paths run in Linux CI.

#![deny(unsafe_code)]

use hex_toolkit::audio::AudioFormat;
use hextk_audio::{
    AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_DEVICE_INVALIDATED,
    AUDCLNT_E_UNSUPPORTED_FORMAT, AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMOPTIONS_MATCH_FORMAT,
    AUDCLNT_STREAMOPTIONS_NONE, AUDCLNT_STREAMOPTIONS_RAW, AudioAccelCapabilities,
    AudioAccelController, AudioAccelPolicy, AudioFallbackReason, AudioOutputMode,
    AudioStreamCategory, AudioWorkloadHint, Guid, HNS_PER_MILLISECOND, IID_IAUDIO_CLIENT,
    IID_IAUDIO_CLIENT2, IID_IAUDIO_CLIENT3, IID_ISIMPLE_AUDIO_VOLUME, MockWasapiBackend, SimdIsa,
    WASAPI_EXCLUSIVE_MAX_TARGET_PERIOD_HNS, WasapiAccelCaps, WasapiBackendError,
    WasapiEndpointCaps, WasapiOffloadSession, WasapiStreamConfig, WasapiStreamMode, WaveFormatEx,
    AudioClientProperties, frames_to_hns, hns_to_frames, reset_sound_acceleration,
    set_hardware_dsp_offload, set_sound_acceleration,
};
use std::mem::{align_of, offset_of, size_of};
use std::sync::Mutex;

static GLOBAL_TOGGLE_LOCK: Mutex<()> = Mutex::new(());

fn windows_controller_for_caps(caps: &WasapiEndpointCaps) -> AudioAccelController {
    let accel_caps = AudioAccelCapabilities {
        simd: SimdIsa::X86Avx2Fma,
        wasapi: caps.to_accel_caps(),
        ..AudioAccelCapabilities::default()
    };
    let ctrl = AudioAccelController::with_capabilities(
        accel_caps,
        AudioAccelPolicy::PreferHardwareOffload,
    );
    let _ = ctrl.set_workload(AudioWorkloadHint {
        ultra_low_latency: true,
        ..AudioWorkloadHint::default()
    });
    ctrl
}

#[test]
fn abi_layout_for_audio_client_properties_and_com_guids() {
    assert_eq!(size_of::<Guid>(), 16);
    assert_eq!(align_of::<Guid>(), 4);
    assert_eq!(size_of::<WaveFormatEx>(), 18);
    assert_eq!(size_of::<AudioStreamCategory>(), 4);

    assert_eq!(size_of::<AudioClientProperties>(), 16);
    assert_eq!(align_of::<AudioClientProperties>(), 4);
    assert_eq!(offset_of!(AudioClientProperties, cb_size), 0);
    assert_eq!(offset_of!(AudioClientProperties, b_is_offload), 4);
    assert_eq!(offset_of!(AudioClientProperties, e_category), 8);
    assert_eq!(offset_of!(AudioClientProperties, options), 12);

    let props = AudioClientProperties::new(
        true,
        AudioStreamCategory::Media,
        AUDCLNT_STREAMOPTIONS_RAW,
    );
    assert_eq!(props.cb_size, 16);
    assert_eq!(props.b_is_offload, 1);
    assert!(props.is_offload());
    assert_eq!(props.e_category as u32, 11);
    assert_eq!(AudioStreamCategory::Communications as u32, 3);
    assert_eq!(AudioStreamCategory::GameEffects as u32, 6);
    assert_eq!(AudioStreamCategory::Speech as u32, 9);
    assert_eq!(props.options, AUDCLNT_STREAMOPTIONS_RAW);

    assert_eq!(AUDCLNT_SHAREMODE_SHARED, 0);
    assert_eq!(AUDCLNT_SHAREMODE_EXCLUSIVE, 1);
    assert_eq!(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 0x0004_0000);
    assert_eq!(AUDCLNT_STREAMOPTIONS_NONE, 0x0);
    assert_eq!(AUDCLNT_STREAMOPTIONS_RAW, 0x1);
    assert_eq!(AUDCLNT_STREAMOPTIONS_MATCH_FORMAT, 0x2);

    assert_eq!(
        IID_IAUDIO_CLIENT2,
        Guid {
            data1: 0x7267_78CD,
            data2: 0xF60A,
            data3: 0x4EDA,
            data4: [0x82, 0xDE, 0xE4, 0x76, 0x10, 0xCD, 0x78, 0xAA],
        }
    );
    assert_eq!(
        IID_IAUDIO_CLIENT3,
        Guid {
            data1: 0x7ED4_EE07,
            data2: 0x8E67,
            data3: 0x4CD4,
            data4: [0x8C, 0x1A, 0x2B, 0x7A, 0x59, 0x87, 0xAD, 0x42],
        }
    );
    assert_eq!(
        IID_ISIMPLE_AUDIO_VOLUME,
        Guid {
            data1: 0x87CE_5498,
            data2: 0x68D6,
            data3: 0x44E5,
            data4: [0x92, 0x15, 0x6D, 0xA4, 0x7E, 0xF8, 0x83, 0xD8],
        }
    );
    assert_ne!(IID_IAUDIO_CLIENT, IID_IAUDIO_CLIENT2);
    assert_ne!(IID_IAUDIO_CLIENT2, IID_IAUDIO_CLIENT3);

    assert_eq!(AUDCLNT_E_DEVICE_INVALIDATED, 0x8889_0004u32 as i32);
    assert_eq!(AUDCLNT_E_UNSUPPORTED_FORMAT, 0x8889_0008u32 as i32);
    assert_eq!(AUDCLNT_E_DEVICE_IN_USE, 0x8889_000Au32 as i32);
    assert_eq!(AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, 0x8889_0019u32 as i32);

    assert_eq!(
        WasapiBackendError::from_hresult(AUDCLNT_E_DEVICE_IN_USE),
        WasapiBackendError::DeviceInUse
    );
    assert_eq!(
        WasapiBackendError::from_hresult(AUDCLNT_E_UNSUPPORTED_FORMAT),
        WasapiBackendError::UnsupportedFormat
    );
    assert_eq!(
        WasapiBackendError::from_hresult(AUDCLNT_E_DEVICE_INVALIDATED),
        WasapiBackendError::EndpointDisconnected
    );
    assert_eq!(
        WasapiBackendError::from_hresult(AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED),
        WasapiBackendError::BufferSizeNotAligned { aligned_frames: 0 }
    );
}

#[test]
fn exclusive_mode_negotiates_sub_3ms_period_alignment_and_event_pacing() {
    let _guard = GLOBAL_TOGGLE_LOCK.lock().unwrap();
    reset_sound_acceleration();

    let format = AudioFormat::new(48_000, 2).unwrap();
    let caps = WasapiEndpointCaps {
        min_period_hns: 26_667,
        default_period_hns: 100_000,
        aligned_exclusive_frames: Some(128),
        ..WasapiEndpointCaps::default()
    };
    let mut backend = MockWasapiBackend::new(caps.clone());
    backend.simulate_alignment_retry_once = true;

    let mut cfg = WasapiStreamConfig::exclusive_low_latency(format);
    cfg.target_period_hns = 20_000;
    let ctrl = windows_controller_for_caps(&caps);

    let mut session = WasapiOffloadSession::open(backend, cfg, Some(ctrl)).unwrap();
    assert_eq!(session.mode(), WasapiStreamMode::ExclusiveEventDriven);
    assert!(session.active_stream().event_driven);
    assert!(session.active_stream().mmcss_pro_audio_active);
    assert_eq!(session.active_stream().mode.share_mode_flag(), AUDCLNT_SHAREMODE_EXCLUSIVE);
    assert!(session.negotiated_period_hns() <= WASAPI_EXCLUSIVE_MAX_TARGET_PERIOD_HNS);
    assert_eq!(session.negotiated_period_hns(), frames_to_hns(128, 48_000));
    assert_eq!(session.negotiated_period_us(), 2_666);
    assert_eq!(session.backend().open_attempts.len(), 2);
    assert!(session.fallback_history().is_empty());

    let block = vec![0.25f32; 128 * 2];
    for _ in 0..4 {
        let report = session.pump_block(&block, 50).unwrap();
        assert_eq!(report.frames_rendered, 128);
        assert_eq!(report.mode, WasapiStreamMode::ExclusiveEventDriven);
        assert!(report.event_waited);
        assert!(!report.recovered_from_fallback);
    }
    assert_eq!(session.events_serviced(), 4);
    assert_eq!(session.backend().event_waits, 4);
    assert_eq!(session.backend().total_frames_rendered, 512);

    let stats = session.telemetry().snapshot();
    assert_eq!(stats.blocks_processed, 4);
    assert_eq!(stats.frames_processed, 512);
    assert_eq!(stats.fallback_transitions, 0);
}

#[test]
fn hardware_offload_clamps_buffer_limits_and_delegates_volume_and_mute() {
    let _guard = GLOBAL_TOGGLE_LOCK.lock().unwrap();
    reset_sound_acceleration();

    let format = AudioFormat::new(48_000, 2).unwrap();
    let caps = WasapiEndpointCaps {
        offload_min_duration_hns: 400_000,
        offload_max_duration_hns: 1_500_000,
        ..WasapiEndpointCaps::default()
    };

    // Request below endpoint minimum clamps up to 40 ms (400_000 HNS).
    let cfg_low = WasapiStreamConfig::hardware_offload(format, 100_000);
    let session_low =
        WasapiOffloadSession::open(MockWasapiBackend::new(caps.clone()), cfg_low, None).unwrap();
    assert_eq!(session_low.mode(), WasapiStreamMode::HardwareOffload);
    assert_eq!(session_low.negotiated_buffer_hns(), 400_000);
    assert!(session_low.active_stream().client_properties.is_offload());
    assert!(session_low.telemetry().snapshot().offload_active);

    // Request above endpoint maximum clamps down to 150 ms (1_500_000 HNS).
    let cfg_high = WasapiStreamConfig::hardware_offload(format, 5_000_000);
    let mut session_high =
        WasapiOffloadSession::open(MockWasapiBackend::new(caps.clone()), cfg_high, None).unwrap();
    assert_eq!(session_high.mode(), WasapiStreamMode::HardwareOffload);
    assert_eq!(session_high.negotiated_buffer_hns(), 1_500_000);
    assert_eq!(
        session_high.active_stream().buffer_frames,
        hns_to_frames(1_500_000, 48_000)
    );

    // Delegate volume and mute to hardware endpoint (clamping out-of-range values).
    assert_eq!(session_high.set_hardware_volume(0.625).unwrap(), 0.625);
    assert_eq!(session_high.volume(), 0.625);
    assert_eq!(session_high.backend().hardware_volume, 0.625);

    assert_eq!(session_high.set_hardware_volume(2.5).unwrap(), 1.0);
    assert_eq!(session_high.set_hardware_volume(-0.2).unwrap(), 0.0);
    assert_eq!(session_high.set_hardware_volume(f32::NAN).unwrap(), 1.0);
    assert_eq!(session_high.backend().volume_calls, 4);

    assert!(session_high.set_hardware_mute(true).unwrap());
    assert!(session_high.is_muted());
    assert!(session_high.backend().hardware_muted);
    assert!(!session_high.set_hardware_mute(false).unwrap());
    assert!(!session_high.is_muted());
    assert_eq!(session_high.backend().mute_calls, 2);

    // Request inside bounds passes through unchanged.
    let cfg_mid = WasapiStreamConfig::hardware_offload(format, 90 * HNS_PER_MILLISECOND);
    let session_mid =
        WasapiOffloadSession::open(MockWasapiBackend::new(caps), cfg_mid, None).unwrap();
    assert_eq!(session_mid.negotiated_buffer_hns(), 900_000);
}

#[test]
fn automatic_fallback_to_shared_on_device_in_use_unsupported_format_and_hot_unplug() {
    let _guard = GLOBAL_TOGGLE_LOCK.lock().unwrap();
    reset_sound_acceleration();

    let format = AudioFormat::new(48_000, 2).unwrap();
    let caps = WasapiEndpointCaps::default();

    // 1. DeviceInUse at open time falls back cleanly to Shared and updates Observable.
    let ctrl_busy = windows_controller_for_caps(&caps);
    let obs_busy = ctrl_busy.status_observable();
    let gen_before_busy = obs_busy.generation();

    let mut backend_busy = MockWasapiBackend::new(caps.clone());
    backend_busy.fail_exclusive_with = Some(WasapiBackendError::DeviceInUse);
    let session_busy = WasapiOffloadSession::open(
        backend_busy,
        WasapiStreamConfig::exclusive_low_latency(format),
        Some(ctrl_busy.clone()),
    )
    .unwrap();
    assert_eq!(session_busy.mode(), WasapiStreamMode::Shared);
    assert_eq!(
        session_busy.last_fallback_reason(),
        Some(AudioFallbackReason::ExclusiveDeviceBusy)
    );
    assert!(obs_busy.generation() > gen_before_busy);
    assert_eq!(obs_busy.get().plan.output, AudioOutputMode::StandardShared);
    assert_eq!(
        obs_busy.get().plan.fallback_reason,
        Some(AudioFallbackReason::ExclusiveDeviceBusy)
    );
    assert_eq!(obs_busy.get().stats.fallback_transitions, 1);

    // 2. UnsupportedFormat at open time falls back cleanly to Shared.
    let ctrl_fmt = windows_controller_for_caps(&caps);
    let obs_fmt = ctrl_fmt.status_observable();
    let mut backend_fmt = MockWasapiBackend::new(caps.clone());
    backend_fmt.fail_offload_with = Some(WasapiBackendError::UnsupportedFormat);
    let session_fmt = WasapiOffloadSession::open(
        backend_fmt,
        WasapiStreamConfig::hardware_offload(format, 800_000),
        Some(ctrl_fmt.clone()),
    )
    .unwrap();
    assert_eq!(session_fmt.mode(), WasapiStreamMode::Shared);
    assert_eq!(
        session_fmt.last_fallback_reason(),
        Some(AudioFallbackReason::UnsupportedHardwareFormat)
    );
    assert_eq!(obs_fmt.get().plan.output, AudioOutputMode::StandardShared);
    assert_eq!(obs_fmt.get().stats.fallback_transitions, 1);
    assert!(!obs_fmt.get().stats.offload_active);

    // 3. EndpointDisconnected at open time falls back cleanly to Shared.
    let ctrl_open_disc = windows_controller_for_caps(&caps);
    let mut backend_open_disc = MockWasapiBackend::new(caps.clone());
    backend_open_disc.fail_exclusive_with = Some(WasapiBackendError::EndpointDisconnected);
    let session_open_disc = WasapiOffloadSession::open(
        backend_open_disc,
        WasapiStreamConfig::exclusive_low_latency(format),
        Some(ctrl_open_disc.clone()),
    )
    .unwrap();
    assert_eq!(session_open_disc.mode(), WasapiStreamMode::Shared);
    assert_eq!(
        session_open_disc.last_fallback_reason(),
        Some(AudioFallbackReason::EndpointDisconnected)
    );
    assert_eq!(
        ctrl_open_disc.status().plan.fallback_reason,
        Some(AudioFallbackReason::EndpointDisconnected)
    );

    // 4. Live hot-unplug (EndpointDisconnected) mid-stream recovers seamlessly to Shared.
    let ctrl_unplug = windows_controller_for_caps(&caps);
    let obs_unplug = ctrl_unplug.status_observable();

    let backend_live = MockWasapiBackend::new(caps);
    let mut session_live = WasapiOffloadSession::open(
        backend_live,
        WasapiStreamConfig::hardware_offload(format, 1_000_000),
        Some(ctrl_unplug.clone()),
    )
    .unwrap();
    assert_eq!(session_live.mode(), WasapiStreamMode::HardwareOffload);
    session_live.set_hardware_volume(0.75).unwrap();
    session_live.set_hardware_mute(false).unwrap();

    let block = vec![0.1f32; 256 * 2];
    let ok_first = session_live.pump_block(&block, 50).unwrap();
    assert_eq!(ok_first.mode, WasapiStreamMode::HardwareOffload);
    assert!(!ok_first.recovered_from_fallback);

    // Trigger live USB DAC hot-unplug before next block.
    let gen_before_unplug = obs_unplug.generation();
    session_live.backend_mut().trigger_hot_unplug();
    let recovered = session_live.pump_block(&block, 50).unwrap();
    assert_eq!(recovered.frames_rendered, 256);
    assert_eq!(recovered.mode, WasapiStreamMode::Shared);
    assert!(recovered.recovered_from_fallback);
    assert_eq!(session_live.mode(), WasapiStreamMode::Shared);
    assert_eq!(
        session_live.last_fallback_reason(),
        Some(AudioFallbackReason::EndpointDisconnected)
    );
    assert_eq!(session_live.backend().hardware_volume, 0.75);
    assert!(obs_unplug.generation() > gen_before_unplug);
    assert_eq!(obs_unplug.get().plan.output, AudioOutputMode::StandardShared);
    assert_eq!(
        obs_unplug.get().plan.fallback_reason,
        Some(AudioFallbackReason::EndpointDisconnected)
    );
    assert!(!obs_unplug.get().stats.offload_active);
    assert_eq!(obs_unplug.get().stats.fallback_transitions, 1);
}

#[test]
fn global_accel_toggles_bypass_exclusive_and_offload_transparently() {
    let _guard = GLOBAL_TOGGLE_LOCK.lock().unwrap();
    reset_sound_acceleration();

    let format = AudioFormat::new(48_000, 2).unwrap();
    let caps = WasapiEndpointCaps::default();

    // Disable only hardware DSP offload: must open Shared without touching Exclusive/Offload.
    set_hardware_dsp_offload(false);

    let mut backend_excl = MockWasapiBackend::new(caps.clone());
    backend_excl.fail_exclusive_with = Some(WasapiBackendError::DeviceInUse);
    let session_excl = WasapiOffloadSession::open(
        backend_excl,
        WasapiStreamConfig::exclusive_low_latency(format),
        None,
    )
    .unwrap();
    assert_eq!(session_excl.mode(), WasapiStreamMode::Shared);
    assert!(session_excl.fallback_history().is_empty());
    assert_eq!(session_excl.backend().open_attempts.len(), 1);
    assert_eq!(session_excl.backend().open_attempts[0].mode, WasapiStreamMode::Shared);

    let mut backend_off = MockWasapiBackend::new(caps.clone());
    backend_off.fail_offload_with = Some(WasapiBackendError::OffloadNotCapable);
    let session_off = WasapiOffloadSession::open(
        backend_off,
        WasapiStreamConfig::hardware_offload(format, 1_000_000),
        None,
    )
    .unwrap();
    assert_eq!(session_off.mode(), WasapiStreamMode::Shared);
    assert!(session_off.fallback_history().is_empty());
    assert_eq!(session_off.backend().open_attempts.len(), 1);
    assert_eq!(session_off.backend().open_attempts[0].mode, WasapiStreamMode::Shared);

    // Re-enable hardware offload, then disable master sound acceleration toggle.
    set_hardware_dsp_offload(true);
    set_sound_acceleration(false);

    let mut backend_master_off = MockWasapiBackend::new(caps.clone());
    backend_master_off.fail_offload_with = Some(WasapiBackendError::EndpointDisconnected);
    let session_master_off = WasapiOffloadSession::open(
        backend_master_off,
        WasapiStreamConfig::hardware_offload(format, 1_000_000),
        None,
    )
    .unwrap();
    assert_eq!(session_master_off.mode(), WasapiStreamMode::Shared);
    assert!(session_master_off.fallback_history().is_empty());
    assert_eq!(session_master_off.backend().open_attempts.len(), 1);
    assert_eq!(
        session_master_off.backend().open_attempts[0].mode,
        WasapiStreamMode::Shared
    );

    // Restore defaults and confirm hardware offload activates again cleanly.
    reset_sound_acceleration();
    let session_restored = WasapiOffloadSession::open(
        MockWasapiBackend::new(caps.clone()),
        WasapiStreamConfig::hardware_offload(format, 1_000_000),
        None,
    )
    .unwrap();
    assert_eq!(session_restored.mode(), WasapiStreamMode::HardwareOffload);
    assert_eq!(
        caps.to_accel_caps(),
        WasapiAccelCaps {
            exclusive_supported: true,
            hardware_offload_supported: true,
            min_period_us: 2_666,
        }
    );
}
