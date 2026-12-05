//! Module: hex_toolkit.tests.verify_hex.a4.audio
//! Purpose: Prove audio leftovers on the fake ALSA kernel: notified ring playback relinquishes
//! caller readiness waiters and keeps no readable registration on complete staged sources;
//! channel-map catalogs refuse maps wider than the advertised slots; paired native mixers read
//! dB metadata only for explicitly mapped volume channels without opening another descriptor.
//! Created: 2026-11-29
//! Architecture: The hex3 fake card and fake PCM stand in for /dev/snd; no real node is opened.
//! Expected mixes come from an independent PcmMixer. Wake counts come from counting wakers.

use crate::fake_alsa::abi::{ACCESS_READ, CHMAP_POSITION_LAST, IFACE_PCM, TLV_CHMAP_FIXED};
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::fake_alsa::{FakeElement, call_names};
use crate::hex_a3_support::{PERIOD, RATE, STEREO, drive, finish, pcm, running, signal};
use crate::hex_b3_support::{
    MASTER_SWITCH, MASTER_VOLUME, MONO_VOLUME, SOURCE_DEVICE, card, card_with, control_worker,
    device_reply, endpoint, id_named, request, switch_binding, volume_binding,
};
use hex_toolkit::ChannelPosition::FrontCenter;
use hex_toolkit::{
    AudioControlInfo, AudioControlOpenMode, AudioDeviceError, AudioDeviceReply, AudioDeviceRequest,
    AudioPcmDirection, AudioPcmFormat, AudioPcmMixAlignment, AudioPcmRingPlayback,
    AudioPcmRingPlaybackCause, AudioPcmRingPlaybackEvent, AudioPcmRingPlaybackNotifiedCreateReason,
    AudioPcmWorker, AudioPcmWorkerReply, AudioPcmWorkerRequest, ChannelPosition, NativeMixer,
    NativeMixerBinding, NativeMixerControlRole, NativeMixerError, PcmMixInput, PcmMixOutputPolicy,
    PcmMixSourcePlan, PcmMixer, PcmMixingPlan, PcmRingMixUnderrun, PcmRoutingMatrix, Volume,
    pcm_notified_stream,
};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Wake, Waker};
use std::time::{Duration, Instant};

const MONO: [ChannelPosition; 1] = [FrontCenter];
const IDENTITY: [f64; 4] = [1.0, 0.0, 0.0, 1.0];
const SPLIT: [f64; 2] = [1.0, -1.0];
const BLOCK: usize = PERIOD;
const STAGE_WAIT: Duration = Duration::from_secs(5);
const STAGE_STEP: Duration = Duration::from_millis(2);
const TLV_CONTAINER: u32 = 0;
const TLV_CHMAP_VARIABLE: u32 = 0x102;
const TLV_WORD_BYTES: u32 = 4;
const CHMAP_FL: u32 = 3;
const CHMAP_FR: u32 = 4;
const CHMAP_FC: u32 = 5;
const NARROW_SLOTS: usize = 2;
const WIDE_FIXED_DEVICE: u32 = 7;
const WIDE_VARIABLE_DEVICE: u32 = 8;
const FITTING_DEVICE: u32 = 9;
const CHANNEL_MAP_NAME: &str = "Playback Channel Map";

struct CountWake(AtomicUsize);

impl Wake for CountWake {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn counter() -> (Arc<CountWake>, Waker) {
    let count = Arc::new(CountWake(AtomicUsize::new(0)));
    (count.clone(), Waker::from(count))
}

fn wakes(count: &CountWake) -> usize {
    count.0.load(Ordering::SeqCst)
}

fn mixing_plan() -> PcmMixingPlan {
    let routing = |input: &[ChannelPosition], coefficients: &[f64], gain: f32| PcmMixSourcePlan {
        routing: PcmRoutingMatrix::new(input, &STEREO, coefficients).unwrap(),
        gain: Volume::new(gain).unwrap(),
    };
    PcmMixingPlan::new(
        &STEREO,
        &[
            routing(&STEREO, &IDENTITY, 0.5),
            routing(&MONO, &SPLIT, 1.0),
        ],
        Volume::new(1.0).unwrap(),
        PcmMixOutputPolicy::ClampNormalized,
    )
    .unwrap()
}

fn mono(frames: usize, seed: usize) -> Vec<f32> {
    signal(frames, seed)
        .iter()
        .step_by(STEREO.len())
        .map(|value| value * 0.25)
        .collect()
}

fn reference(stereo: &[f32], mono: &[f32]) -> Vec<f32> {
    let frames = mono.len();
    let mut mixer = PcmMixer::new(mixing_plan(), frames).unwrap();
    let mut output = vec![0.0; frames * STEREO.len()];
    mixer
        .process_into(
            &[
                PcmMixInput {
                    channels: &STEREO,
                    samples: stereo,
                },
                PcmMixInput {
                    channels: &MONO,
                    samples: mono,
                },
            ],
            frames,
            &mut output,
        )
        .unwrap();
    output
}

fn alignment() -> AudioPcmMixAlignment {
    AudioPcmMixAlignment {
        start_frame: 0,
        frames: BLOCK,
        sample_rate: RATE,
    }
}

#[test]
fn notified_playback_relinquishes_caller_waiters_and_staged_sources_keep_no_registration() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut stereo_producer, mut stereo_consumer) =
        pcm_notified_stream(&STEREO, 2 * BLOCK).unwrap();
    let (mut mono_producer, mono_consumer) = pcm_notified_stream(&MONO, BLOCK).unwrap();
    let (caller, caller_waker) = counter();
    let mut scratch = vec![0.0; BLOCK * STEREO.len()];
    assert!(
        stereo_consumer
            .poll_pop_interleaved(&mut Context::from_waker(&caller_waker), &mut scratch)
            .is_pending()
    );
    let rejected = match AudioPcmRingPlayback::new_notified(
        &worker,
        PcmMixer::new(mixing_plan(), BLOCK).unwrap(),
        vec![stereo_consumer],
        alignment(),
        PcmRingMixUnderrun::WaitForAll,
    ) {
        Err(error) => error,
        Ok(_) => panic!("one consumer for a two-source plan must be refused"),
    };
    assert!(matches!(
        rejected.reason,
        AudioPcmRingPlaybackNotifiedCreateReason::Mixing(_)
    ));
    assert_eq!(rejected.sources.len(), 1, "the consumer is restored");
    let first = signal(BLOCK, 31);
    stereo_producer.push_interleaved(&first).unwrap();
    assert_eq!(
        wakes(&caller),
        0,
        "construction relinquished the caller's readable waiter, even on refusal"
    );

    let mut sources = rejected.sources;
    sources.push(mono_consumer);
    let mut playback = AudioPcmRingPlayback::new_notified(
        &worker,
        rejected.mixer,
        sources,
        alignment(),
        PcmRingMixUnderrun::WaitForAll,
    )
    .unwrap();
    let deadline = Instant::now() + STAGE_WAIT;
    loop {
        let mut next = playback.next();
        assert!(crate::hex_a3_support::poll_once(&mut next).is_pending());
        drop(next);
        let staged = playback.source_progress().is_some_and(|progress| {
            progress.pending
                && progress.sources()[0].frames_read == BLOCK
                && progress.sources()[1].frames_read == 0
        });
        if staged {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the stereo block was never staged"
        );
        std::thread::sleep(STAGE_STEP);
    }
    let mut next = playback.next();
    let (armed, armed_waker) = counter();
    assert!(
        std::pin::Pin::new(&mut next)
            .poll(&mut Context::from_waker(&armed_waker))
            .is_pending()
    );
    let second = signal(BLOCK, 32);
    stereo_producer.push_interleaved(&second).unwrap();
    assert_eq!(
        wakes(&armed),
        0,
        "the staged complete stereo source holds no readable registration"
    );
    let mono_block = mono(BLOCK, 33);
    mono_producer.push_interleaved(&mono_block).unwrap();
    assert!(
        wakes(&armed) >= 1,
        "the incomplete source's publication wakes it"
    );
    let AudioPcmRingPlaybackEvent::Block(block) = drive(&mut next, &pcm).unwrap() else {
        panic!("a block once every source published");
    };
    drop(next);
    let AudioPcmWorkerReply::FloatTransferred { buffer, .. } = block.native.reply else {
        panic!("float reply");
    };
    assert_eq!(buffer, reference(&first, &mono_block));

    playback.continue_with_buffer(buffer).unwrap();
    playback.control().stop();
    let mut next = playback.next();
    let AudioPcmRingPlaybackEvent::Finished(recovery) = drive(&mut next, &pcm).unwrap() else {
        panic!("terminal recovery");
    };
    drop(next);
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::Cancelled
    ));
    let before = wakes(&armed);
    let mut restored = recovery.notified_sources.unwrap();
    assert_eq!(restored.len(), 2);
    mono_producer.push_interleaved(&mono(BLOCK, 34)).unwrap();
    assert_eq!(
        wakes(&armed),
        before,
        "the finished playback left no registration behind"
    );
    let (reader, reader_waker) = counter();
    let mut mono_out = vec![0.0; BLOCK];
    let mut context = Context::from_waker(&reader_waker);
    assert!(
        restored[1]
            .poll_pop_interleaved(&mut context, &mut mono_out)
            .is_ready(),
        "restored consumers read on their own"
    );
    assert!(
        restored[1]
            .poll_pop_interleaved(&mut context, &mut mono_out)
            .is_pending()
    );
    mono_producer.push_interleaved(&mono(BLOCK, 35)).unwrap();
    assert_eq!(wakes(&reader), 1, "and own fresh registrations");
    drop(restored);
    drop(playback);
    finish(worker);
    assert_clean_process();
}

/// A container of channel-map items, each with its TLV type and raw positions.
fn chmap_tlv(items: &[(u32, &[u32])]) -> Vec<u32> {
    let mut payload = Vec::new();
    for (kind, positions) in items {
        payload.extend([*kind, positions.len() as u32 * TLV_WORD_BYTES]);
        payload.extend_from_slice(positions);
    }
    let mut words = vec![TLV_CONTAINER, payload.len() as u32 * TLV_WORD_BYTES];
    words.extend(payload);
    words
}

fn chmap_element(device: u32, items: &[(u32, &[u32])]) -> FakeElement {
    FakeElement::integer(CHANNEL_MAP_NAME, NARROW_SLOTS, 0, CHMAP_POSITION_LAST, 0)
        .interface(IFACE_PCM, device, 0)
        .access(ACCESS_READ)
        .tlv(chmap_tlv(items))
}

#[test]
fn channel_map_catalogs_refuse_maps_wider_than_the_advertised_slots() {
    let wide = [CHMAP_FL, CHMAP_FR, CHMAP_FC];
    let card = card_with(vec![
        chmap_element(WIDE_FIXED_DEVICE, &[(TLV_CHMAP_FIXED, &wide)]),
        chmap_element(
            WIDE_VARIABLE_DEVICE,
            &[(TLV_CHMAP_FIXED, &[CHMAP_FL]), (TLV_CHMAP_VARIABLE, &wide)],
        ),
        chmap_element(
            FITTING_DEVICE,
            &[
                (TLV_CHMAP_FIXED, &[CHMAP_FC]),
                (TLV_CHMAP_VARIABLE, &[CHMAP_FR, CHMAP_FL]),
            ],
        ),
    ]);
    let worker = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let AudioDeviceReply::Controls(ids) = device_reply(&worker, AudioDeviceRequest::ListControls)
    else {
        panic!("controls");
    };
    let catalog = |device: u32| {
        let id = *ids
            .iter()
            .find(|id| id.name() == CHANNEL_MAP_NAME && id.device() == device)
            .unwrap();
        let AudioDeviceReply::ControlTlv(tlv) =
            device_reply(&worker, AudioDeviceRequest::ReadChannelMapTlv(id))
        else {
            panic!("channel map TLV");
        };
        tlv.parse_channel_map_metadata()
    };
    for device in [WIDE_FIXED_DEVICE, WIDE_VARIABLE_DEVICE] {
        assert!(
            matches!(
                catalog(device),
                Err(AudioDeviceError::ChannelMapCapacityMismatch {
                    channels: 3,
                    value_count: NARROW_SLOTS
                })
            ),
            "device {device}"
        );
    }
    let fitting = catalog(FITTING_DEVICE).unwrap();
    let counts: Vec<usize> = fitting
        .maps()
        .iter()
        .map(|map| map.channel_count())
        .collect();
    assert_eq!(counts, vec![1, 2], "maps narrower than the slots are kept");
    let raw: Vec<u32> = fitting.maps()[1]
        .positions()
        .iter()
        .map(|position| position.raw())
        .collect();
    assert_eq!(
        raw,
        vec![CHMAP_FR, CHMAP_FL],
        "positions keep their literal order"
    );
    drop(worker);
    assert_clean_process();
}

fn paired_info(worker: &AudioPcmWorker, name: &str) -> AudioControlInfo {
    let AudioPcmWorkerReply::Controls(Ok(ids)) =
        block_on(worker.submit(AudioPcmWorkerRequest::ListControls).unwrap()).unwrap()
    else {
        panic!("controls");
    };
    let AudioPcmWorkerReply::ControlInfo { outcome, .. } = block_on(
        worker
            .submit(AudioPcmWorkerRequest::ControlInfo(id_named(&ids, name)))
            .unwrap(),
    )
    .unwrap() else {
        panic!("info");
    };
    outcome.unwrap()
}

#[test]
fn paired_db_reads_need_an_explicit_volume_mapping_and_readable_tlv() {
    let card = card();
    let worker = AudioPcmWorker::new_with_controls(
        endpoint(SOURCE_DEVICE, AudioPcmDirection::Playback),
        request(AudioPcmFormat::Signed16Le),
        card.paired_factory(
            SOURCE_DEVICE,
            AudioPcmDirection::Playback,
            AudioControlOpenMode::ReadWrite,
        ),
    )
    .unwrap();
    let AudioPcmWorkerReply::ControlCardInfo {
        card: identity,
        source,
        ..
    } = block_on(
        worker
            .submit(AudioPcmWorkerRequest::ControlCardInfo)
            .unwrap(),
    )
    .unwrap()
    else {
        panic!("card reply");
    };
    let attach = |bindings: Vec<NativeMixerBinding>| {
        block_on(NativeMixer::attach_paired(
            worker.clone(),
            source,
            identity.clone(),
            bindings,
        ))
        .unwrap()
    };
    let mute_only = attach(vec![switch_binding(paired_info(&worker, MASTER_SWITCH))]);
    card.clear_calls();
    let failure = block_on(mute_only.read_db_metadata(ChannelPosition::FrontLeft)).unwrap_err();
    assert!(matches!(failure.cause, NativeMixerError::UnmappedChannel));
    let snapshot = block_on(mute_only.read()).unwrap();
    assert!(
        snapshot
            .channels
            .iter()
            .all(|channel| channel.volume.is_none() && channel.mute.is_some()),
        "a mute binding reads no volume"
    );

    let stereo = attach(vec![volume_binding(paired_info(&worker, MASTER_VOLUME))]);
    card.clear_calls();
    let failure = block_on(stereo.read_db_metadata(FrontCenter)).unwrap_err();
    assert!(
        matches!(failure.cause, NativeMixerError::UnmappedChannel),
        "no channel is guessed for an unmapped speaker"
    );
    assert!(
        !call_names(&card.calls()).contains(&"TLV_READ"),
        "unmapped requests read no TLV"
    );
    assert!(block_on(stereo.read_db_metadata(ChannelPosition::FrontRight)).is_ok());

    let mono_binding = NativeMixerBinding::new(
        paired_info(&worker, MONO_VOLUME),
        &MONO,
        NativeMixerControlRole::Volume,
    )
    .unwrap();
    let plain = attach(vec![mono_binding]);
    let failure = block_on(plain.read_db_metadata(FrontCenter)).unwrap_err();
    assert!(
        matches!(
            failure.cause,
            NativeMixerError::Device(AudioDeviceError::TlvNotReadable)
        ),
        "{:?}",
        failure.cause
    );
    assert!(block_on(plain.read()).is_ok(), "raw volume still reads");
    assert_eq!(
        card.clients(),
        1,
        "every read went through the paired descriptor"
    );
    drop((mute_only, stereo, plain));
    worker.request_shutdown();
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}
