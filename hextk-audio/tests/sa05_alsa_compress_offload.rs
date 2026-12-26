//! SA05 verification tests: Linux ALSA Compress Offload UAPI ABI, state machine,
//! gapless track handoff, transparent toggles, PCM fallback, and Intel SOF DSP discovery.

#![deny(unsafe_code)]

use hextk_audio::{
    AlsaCompressCaps, AudioAccelCapabilities, AudioAccelController, AudioAccelPolicy,
    AudioFallbackReason, AudioInventory, AudioInventoryCard, AudioOutputMode, AudioWorkloadHint,
    CompressCaps, CompressCodec, CompressError, CompressGaplessMetadata, CompressOffloadSession,
    CompressParams, CompressStreamState, MockCompressBackend, MockCompressOp,
    SNDRV_COMPRESS_AVAIL, SNDRV_COMPRESS_AVAIL64, SNDRV_COMPRESS_DRAIN, SNDRV_COMPRESS_GET_CAPS,
    SNDRV_COMPRESS_GET_CODEC_CAPS, SNDRV_COMPRESS_GET_METADATA, SNDRV_COMPRESS_GET_PARAMS,
    SNDRV_COMPRESS_IOCTL_VERSION, SNDRV_COMPRESS_NEXT_TRACK, SNDRV_COMPRESS_PARTIAL_DRAIN,
    SNDRV_COMPRESS_PAUSE, SNDRV_COMPRESS_RESUME, SNDRV_COMPRESS_SET_METADATA,
    SNDRV_COMPRESS_SET_PARAMS, SNDRV_COMPRESS_START, SNDRV_COMPRESS_STOP, SNDRV_COMPRESS_TSTAMP,
    SNDRV_COMPRESS_TSTAMP64, SNDRV_COMPRESS_VERSION, SofControlKind, SofDspVendor,
    classify_sof_kcontrols, parse_compress_node_name, reset_sound_acceleration,
    set_hardware_dsp_offload, set_sound_acceleration, uapi_layout,
};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

static GLOBAL_ACCEL_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn sa05_uapi_abi_sizes_and_ioctls_match_linux_kernel() {
    let layout = uapi_layout();
    assert_eq!(layout.protocol_version, 0x0000_0401);
    assert_eq!(SNDRV_COMPRESS_VERSION, 0x0000_0401);
    assert_eq!(layout.snd_compressed_buffer, 8);
    assert_eq!(layout.snd_codec_options, 64);
    assert_eq!(layout.snd_codec, 120);
    assert_eq!(layout.snd_compr_params, 132);
    assert_eq!(layout.snd_compr_tstamp, 20);
    assert_eq!(layout.snd_compr_tstamp64, 32);
    assert_eq!(layout.snd_compr_avail, 28);
    assert_eq!(layout.snd_compr_avail64, 40);
    assert_eq!(layout.snd_compr_caps, 196);
    assert_eq!(layout.snd_codec_desc, 348);
    assert_eq!(layout.snd_compr_codec_caps, 11_144);
    assert_eq!(layout.snd_compr_metadata, 36);

    assert_eq!(SNDRV_COMPRESS_IOCTL_VERSION, 0x8004_4300);
    assert_eq!(SNDRV_COMPRESS_GET_CAPS, 0xc0c4_4310);
    assert_eq!(SNDRV_COMPRESS_GET_CODEC_CAPS, 0xeb88_4311);
    assert_eq!(SNDRV_COMPRESS_SET_PARAMS, 0x4084_4312);
    assert_eq!(SNDRV_COMPRESS_GET_PARAMS, 0x8078_4313);
    assert_eq!(SNDRV_COMPRESS_SET_METADATA, 0x4024_4314);
    assert_eq!(SNDRV_COMPRESS_GET_METADATA, 0xc024_4315);
    assert_eq!(SNDRV_COMPRESS_TSTAMP, 0x8014_4320);
    assert_eq!(SNDRV_COMPRESS_AVAIL, 0x801c_4321);
    assert_eq!(SNDRV_COMPRESS_TSTAMP64, 0x8020_4322);
    assert_eq!(SNDRV_COMPRESS_AVAIL64, 0x8028_4323);
    assert_eq!(SNDRV_COMPRESS_PAUSE, 0x0000_4330);
    assert_eq!(SNDRV_COMPRESS_RESUME, 0x0000_4331);
    assert_eq!(SNDRV_COMPRESS_START, 0x0000_4332);
    assert_eq!(SNDRV_COMPRESS_STOP, 0x0000_4333);
    assert_eq!(SNDRV_COMPRESS_DRAIN, 0x0000_4334);
    assert_eq!(SNDRV_COMPRESS_NEXT_TRACK, 0x0000_4335);
    assert_eq!(SNDRV_COMPRESS_PARTIAL_DRAIN, 0x0000_4336);

    for codec in [
        CompressCodec::Pcm,
        CompressCodec::Mp3,
        CompressCodec::Aac,
        CompressCodec::Vorbis,
        CompressCodec::Flac,
        CompressCodec::Alac,
        CompressCodec::Opus,
    ] {
        assert_eq!(CompressCodec::from_uapi_id(codec.to_uapi_id()), Some(codec));
    }
}

#[test]
fn sa05_compress_state_machine_ring_pacing_and_timestamps() {
    let _guard = GLOBAL_ACCEL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    let caps = CompressCaps {
        min_fragment_size: 4_096,
        max_fragment_size: 16_384,
        min_fragments: 2,
        max_fragments: 4,
        ..CompressCaps::default()
    };
    let backend = MockCompressBackend::new(caps);
    let mut session = CompressOffloadSession::open(backend, None);
    assert_eq!(session.state(), CompressStreamState::Open);

    // Invalid state check: cannot start before configure.
    assert!(matches!(
        session.start(),
        Err(CompressError::InvalidState {
            state: CompressStreamState::Open,
            ..
        })
    ));

    // Request out-of-range ring geometry; verify clamping to DSP limits (16 KiB x 4 = 64 KiB).
    let requested = CompressParams::flac(2, 48_000).with_ring(64 * 1024, 16);
    let negotiated = session.configure(requested).expect("configure should succeed");
    assert_eq!(negotiated.fragment_size, 16_384);
    assert_eq!(negotiated.fragments, 4);
    assert_eq!(negotiated.ring_capacity_bytes(), 65_536);
    assert_eq!(session.state(), CompressStreamState::Configured);

    // Prefill the full 64 KiB hardware ring buffer.
    let full_ring = vec![0x5Au8; 65_536];
    let w1 = session.write_chunk(&full_ring, 50).expect("prefill write");
    assert_eq!(w1.bytes_written, 65_536);
    assert!(!w1.waited_on_poll);
    assert_eq!(session.state(), CompressStreamState::Prepared);

    // Next write hits EAGAIN and invokes poll_writable() cleanly (times out with 0 bytes).
    let extra = vec![0xA5u8; 4_096];
    let w2 = session.write_chunk(&extra, 10).expect("full ring poll");
    assert_eq!(w2.bytes_written, 0);
    assert!(w2.waited_on_poll);

    // Start hardware DSP playback and verify offload telemetry is active.
    session.start().expect("start playback");
    assert_eq!(session.state(), CompressStreamState::Running);
    assert!(session.telemetry().snapshot().offload_active);

    // Simulate DSP consuming 32 KiB and rendering 24_000 frames (500 ms @ 48 kHz).
    session
        .backend_mut()
        .expect("backend present")
        .simulate_dsp_consume(32_768, 24_000);

    let avail = session.avail().expect("avail query");
    assert_eq!(avail.avail_bytes, 32_768);
    assert_eq!(avail.timestamp.pcm_io_frames, 24_000);
    assert_eq!(avail.timestamp.playback_position_us(), 500_000);

    let ts = session.timestamp().expect("tstamp query");
    assert_eq!(ts.playback_position_us(), 500_000);

    // Pause -> Resume -> Drain -> Stopped lifecycle.
    session.pause().expect("pause");
    assert_eq!(session.state(), CompressStreamState::Paused);
    session.resume().expect("resume");
    assert_eq!(session.state(), CompressStreamState::Running);

    session.drain().expect("drain to completion");
    assert_eq!(session.state(), CompressStreamState::Stopped);
    assert!(!session.telemetry().snapshot().offload_active);
    assert_eq!(session.telemetry().snapshot().xruns, 0);
}

#[test]
fn sa05_gapless_track_handoff_zero_xruns() {
    let _guard = GLOBAL_ACCEL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    let backend = MockCompressBackend::default();
    let mut session = CompressOffloadSession::open(backend, None);

    let track1 = CompressParams::flac(2, 48_000).with_ring(16_384, 4);
    session.configure(track1).expect("configure track 1");
    session
        .set_gapless_metadata(CompressGaplessMetadata {
            encoder_delay: 576,
            encoder_padding: 1_152,
        })
        .expect("track 1 metadata");

    let track1_data = vec![0x11u8; 32_768];
    session.write_chunk(&track1_data, 50).expect("write track 1");
    session.start().expect("start track 1");

    // Transition seamlessly to Track 2 (Opus 48 kHz) via NEXT_TRACK + PARTIAL_DRAIN.
    let track2 = CompressParams::opus(2, 48_000, 192_000).with_ring(16_384, 4);
    let track2_meta = CompressGaplessMetadata {
        encoder_delay: 312,
        encoder_padding: 640,
    };
    let negotiated2 = session
        .transition_gapless_track(track2, track2_meta)
        .expect("gapless transition");
    assert_eq!(negotiated2.codec, CompressCodec::Opus);
    assert_eq!(session.state(), CompressStreamState::Running);
    assert_eq!(session.gapless_tracks_switched(), 1);

    let track2_data = vec![0x22u8; 16_384];
    let w2 = session.write_chunk(&track2_data, 50).expect("write track 2");
    assert_eq!(w2.bytes_written, 16_384);

    let mock = session.backend().expect("mock backend");
    assert_eq!(mock.gapless_transitions, 1);
    assert_eq!(mock.xrun_count, 0);
    assert_eq!(session.telemetry().snapshot().xruns, 0);

    // Verify exact kernel ioctl order for gapless handoff.
    let next_pos = mock
        .recorded_ops
        .iter()
        .position(|op| matches!(op, MockCompressOp::NextTrack))
        .expect("NEXT_TRACK recorded");
    let partial_pos = mock
        .recorded_ops
        .iter()
        .position(|op| matches!(op, MockCompressOp::PartialDrain))
        .expect("PARTIAL_DRAIN recorded");
    assert!(next_pos < partial_pos);

    session.drain().expect("final drain");
    assert_eq!(session.state(), CompressStreamState::Stopped);
}

#[test]
fn sa05_transparent_toggles_and_graceful_pcm_fallback() {
    let _guard = GLOBAL_ACCEL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    reset_sound_acceleration();

    // 1. Disabling hardware DSP offload toggle forces clean FallbackPcm immediately.
    set_hardware_dsp_offload(false);
    let session_disabled = CompressOffloadSession::open(MockCompressBackend::default(), None);
    assert!(session_disabled.is_fallback_pcm());
    assert_eq!(
        session_disabled.last_fallback_reason(),
        Some(AudioFallbackReason::HardwareOffloadUnavailable)
    );
    assert_eq!(session_disabled.telemetry().snapshot().fallback_transitions, 1);

    // 2. Disabling master sound acceleration also forces clean FallbackPcm.
    set_hardware_dsp_offload(true);
    set_sound_acceleration(false);
    let session_master_off = CompressOffloadSession::open(MockCompressBackend::default(), None);
    assert!(session_master_off.is_fallback_pcm());
    reset_sound_acceleration();

    // 3. Unsupported codec triggers automatic FallbackPcm + reactive AudioAccelController update.
    let caps = AudioAccelCapabilities {
        alsa_compress: AlsaCompressCaps {
            compress_nodes: vec!["/dev/snd/comprC0D0".to_owned()],
            sof_dsp_cards: vec!["card0:sof-hda-dsp".to_owned()],
        },
        ..AudioAccelCapabilities::default()
    };
    let controller = AudioAccelController::with_capabilities(caps, AudioAccelPolicy::Auto);
    let plan = controller.set_workload(AudioWorkloadHint {
        compressed_passthrough: true,
        ..AudioWorkloadHint::default()
    });
    assert_eq!(plan.output, AudioOutputMode::AlsaCompressOffload);

    let dsp_caps = CompressCaps {
        supported_codecs: vec![CompressCodec::Mp3, CompressCodec::Flac],
        ..CompressCaps::default()
    };
    let mut session =
        CompressOffloadSession::open(MockCompressBackend::new(dsp_caps), Some(controller.clone()));
    assert_eq!(session.state(), CompressStreamState::Open);

    let _ = session
        .configure(CompressParams::new(CompressCodec::Alac, 2, 48_000, 0))
        .expect("unsupported codec falls back instead of failing");
    assert!(session.is_fallback_pcm());
    assert_eq!(
        session.last_fallback_reason(),
        Some(AudioFallbackReason::UnsupportedHardwareFormat)
    );
    let status = controller.status_observable().get();
    assert_eq!(
        status.plan.fallback_reason,
        Some(AudioFallbackReason::UnsupportedHardwareFormat)
    );
    assert!(!status.stats.offload_active);

    // 4. Mid-stream device disconnect transitions gracefully to FallbackPcm.
    let mut live_session = CompressOffloadSession::open(MockCompressBackend::default(), None);
    live_session
        .configure(CompressParams::mp3(2, 48_000, 320_000))
        .expect("configure mp3");
    live_session.start().expect("start");
    live_session
        .backend_mut()
        .expect("backend")
        .disconnect_on_next_op = true;
    let report = live_session
        .write_chunk(&[0x33u8; 1024], 10)
        .expect("disconnect returns fallback report");
    assert!(report.fell_back_to_pcm);
    assert!(live_session.is_fallback_pcm());
    assert_eq!(
        live_session.last_fallback_reason(),
        Some(AudioFallbackReason::EndpointDisconnected)
    );
}

#[test]
fn sa05_sof_dsp_topology_and_hardware_kcontrol_discovery() {
    assert_eq!(parse_compress_node_name("comprC0D0"), Some((0, 0)));
    assert_eq!(parse_compress_node_name("comprC2D14"), Some((2, 14)));
    assert_eq!(parse_compress_node_name("pcmC0D0p"), None);
    assert_eq!(parse_compress_node_name("comprCXD0"), None);

    let root = std::env::temp_dir().join(format!(
        "hextk_sa05_sof_topology_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let dev_snd = root.join("dev_snd");
    let sys_sound = root.join("sys_sound");
    let proc_asound = root.join("proc_asound");
    fs::create_dir_all(&dev_snd).expect("mkdir dev_snd");
    fs::create_dir_all(sys_sound.join("card0")).expect("mkdir card0");
    fs::create_dir_all(sys_sound.join("card1")).expect("mkdir card1");
    fs::create_dir_all(sys_sound.join("card2")).expect("mkdir card2");
    fs::create_dir_all(proc_asound.join("card0")).expect("mkdir proc card0");

    // Synthetic /dev/snd/comprC*D* and non-compress entries.
    fs::write(dev_snd.join("comprC0D0"), b"").expect("comprC0D0");
    fs::write(dev_snd.join("comprC0D1"), b"").expect("comprC0D1");
    fs::write(dev_snd.join("pcmC0D0p"), b"").expect("pcmC0D0p");

    // Synthetic sysfs sound cards: Intel SOF, AMD ACP, and ordinary USB audio.
    fs::write(sys_sound.join("card0/id"), "sof-hda-dsp\n").expect("card0 id");
    fs::write(sys_sound.join("card0/driver"), "snd-sof-pci-intel-tgl\n").expect("card0 driver");
    fs::write(sys_sound.join("card1/id"), "acp6x\n").expect("card1 id");
    fs::write(sys_sound.join("card2/id"), "USB-Audio\n").expect("card2 id");
    fs::write(
        proc_asound.join("card0/kcontrols"),
        "PGA1.0 Master Playback Volume\nEQIIR1.0 EQIIR\nMaster Playback Switch\nSOF KPB Capture\n",
    )
    .expect("kcontrols");

    let topology = AudioInventory::scan_sof_dsp_topology_in(
        &dev_snd,
        &sys_sound,
        Some(&proc_asound),
    );
    assert!(topology.has_compress_offload());
    assert!(topology.has_sof_dsp());
    assert_eq!(topology.all_compress_nodes.len(), 2);
    assert_eq!(topology.cards.len(), 2);

    let sof_card = topology.card_for_index(0).expect("card0 Intel SOF");
    assert_eq!(sof_card.vendor, SofDspVendor::IntelSof);
    assert_eq!(sof_card.card_id, "sof-hda-dsp");
    assert_eq!(
        sof_card.driver_name.as_deref(),
        Some("snd-sof-pci-intel-tgl")
    );
    assert_eq!(sof_card.compress_nodes.len(), 2);
    assert!(sof_card
        .hardware_kcontrols
        .iter()
        .any(|k| k.kind == SofControlKind::Equalizer));
    assert!(sof_card
        .hardware_kcontrols
        .iter()
        .any(|k| k.kind == SofControlKind::Volume));
    assert!(sof_card
        .hardware_kcontrols
        .iter()
        .any(|k| k.kind == SofControlKind::Mute));
    assert!(sof_card
        .hardware_kcontrols
        .iter()
        .any(|k| k.kind == SofControlKind::DspPipeline));

    let acp_card = topology.card_for_index(1).expect("card1 AMD ACP");
    assert_eq!(acp_card.vendor, SofDspVendor::AmdAcp);
    assert!(topology.card_for_index(2).is_none());

    let accel_caps = topology.to_alsa_compress_caps();
    assert!(accel_caps.available());
    assert_eq!(accel_caps.compress_nodes.len(), 2);
    assert_eq!(accel_caps.sof_dsp_cards.len(), 2);

    // Verify AudioInventoryCard::is_sof_or_dsp_card classification helper.
    let inv_sof = AudioInventoryCard {
        card_index: 0,
        sysfs_path: PathBuf::from("/sys/class/sound/card0"),
        driver_card_id: Some("sof-hda-dsp".to_owned()),
        identity: None,
        control: None,
        endpoints: Vec::new(),
    };
    let inv_usb = AudioInventoryCard {
        card_index: 2,
        sysfs_path: PathBuf::from("/sys/class/sound/card2"),
        driver_card_id: Some("USB-Audio".to_owned()),
        identity: None,
        control: None,
        endpoints: Vec::new(),
    };
    assert!(inv_sof.is_sof_or_dsp_card());
    assert!(!inv_usb.is_sof_or_dsp_card());

    let classified = classify_sof_kcontrols(["EQFIR1.0 Coeff", "PGA2.0 Volume", "Unrelated"]);
    assert_eq!(classified.len(), 2);

    // Live host probe must never panic or fail on desktop ALSA/PipeWire machines.
    let live_topology = AudioInventory::scan_sof_dsp_topology();
    if !live_topology.has_compress_offload() {
        let _guard = GLOBAL_ACCEL_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        reset_sound_acceleration();
        let auto_session = CompressOffloadSession::open_auto(None);
        assert!(auto_session.is_fallback_pcm());
    }

    let _ = fs::remove_dir_all(&root);
}
