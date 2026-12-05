//! Module: hex_toolkit.tests.verify_hex.ab.pcm_channel_map
//! Purpose: Prove the owned channel-map write report: epoch advance before the Prepared STATUS,
//! map before, attempted/acknowledged flags, readback after a failed write and secondary errors.
//! Created: 2026-12-04
//! Architecture: A stream on the fake self-test card's playback PCM and a separately opened
//! ReadWrite control descriptor of the same card (writable two-slot playback channel map).

use crate::fake_alsa::abi::{CTL_ELEM_WRITE, EINVAL, PCM_STATUS};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeFault, FakeRepeat};
use crate::hex_fake_support::{CHMAP_FL, CHMAP_FR, id_named, request, standard_card};
use hex_toolkit::{
    AudioChannelMapPosition, AudioControlOpenMode, AudioDeviceError, AudioPcmChannelMapWriteError,
    AudioPcmDirection, AudioPcmError, AudioPcmFormat, AudioPcmState,
};

const CHANNEL_MAP: &str = "Playback Channel Map";

fn positions(raw: &[i64]) -> Vec<AudioChannelMapPosition> {
    raw.iter()
        .map(|&position| AudioChannelMapPosition::from_raw(position as u32))
        .collect()
}

#[test]
fn channel_map_write_reports_keep_before_prewrite_attempt_and_after_history() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let mut stream = pcm
        .open_device()
        .unwrap()
        .configure(request(AudioPcmFormat::Signed16Le))
        .unwrap();
    let mut control = card.open_control(AudioControlOpenMode::ReadWrite).unwrap();
    let map = id_named(&control.list_controls().unwrap(), CHANNEL_MAP);
    let straight = positions(&[CHMAP_FL, CHMAP_FR]);
    let swapped = positions(&[CHMAP_FR, CHMAP_FL]);
    let epoch = stream.lifecycle_epoch();
    let mark = pcm.calls().len();
    let refused = stream
        .set_channel_map_report(&mut control, &map, 0, &swapped)
        .unwrap();
    assert_eq!(
        refused.lifecycle_epoch,
        epoch + 1,
        "advanced before the attempt"
    );
    assert_eq!(
        pcm.calls()[mark].command,
        PCM_STATUS,
        "prewrite STATUS dispatched"
    );
    assert_eq!(refused.prewrite_status.unwrap().state, AudioPcmState::Setup);
    assert_eq!(
        refused.before.as_ref().unwrap().positions(),
        straight.as_slice()
    );
    assert!(!refused.attempted && !refused.acknowledged && refused.after.is_none());
    assert!(matches!(
        refused.primary_error,
        Some(AudioPcmChannelMapWriteError::Pcm(
            AudioPcmError::InvalidState {
                state: AudioPcmState::Setup,
                ..
            }
        ))
    ));
    assert!(refused.readback().is_none());
    stream.prepare().unwrap();
    let written = stream
        .set_channel_map_report(&mut control, &map, 0, &swapped)
        .unwrap();
    assert_eq!(written.lifecycle_epoch, epoch + 3);
    assert_eq!(
        written.prewrite_status.unwrap().state,
        AudioPcmState::Prepared
    );
    assert!(written.attempted && written.acknowledged);
    assert_eq!(
        written.before.as_ref().unwrap().positions(),
        straight.as_slice()
    );
    assert_eq!(written.readback().unwrap().positions(), swapped.as_slice());
    assert!(written.primary_error.is_none() && written.secondary_error.is_none());
    let pcm_calls = pcm.calls().len();
    let count = stream
        .set_channel_map_report(&mut control, &map, 0, &swapped[..1])
        .unwrap();
    assert!(matches!(
        count.primary_error,
        Some(AudioPcmChannelMapWriteError::ChannelCount {
            accepted: 2,
            requested: 1
        })
    ));
    assert!(count.before.is_none() && count.prewrite_status.is_none());
    assert_eq!(pcm.calls().len(), pcm_calls, "pure refusal reads nothing");
    assert_eq!(count.lifecycle_epoch, epoch + 4);
    card.inject(CTL_ELEM_WRITE, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let failed = stream
        .set_channel_map_report(&mut control, &map, 0, &straight)
        .unwrap();
    assert!(failed.attempted && !failed.acknowledged);
    assert!(matches!(
        failed.primary_error,
        Some(AudioPcmChannelMapWriteError::Control(AudioDeviceError::Io { ref source, .. }))
            if source.raw_os_error() == Some(EINVAL)
    ));
    assert_eq!(
        failed.after.as_ref().unwrap().positions(),
        swapped.as_slice(),
        "readback after a failed dispatched write is kept"
    );
    assert!(failed.readback().is_none() && failed.secondary_error.is_none());
    card.inject(CTL_ELEM_WRITE, FakeFault::Disconnect, FakeRepeat::Once);
    let removed = stream
        .set_channel_map_report(&mut control, &map, 0, &straight)
        .unwrap();
    assert!(removed.attempted && !removed.acknowledged && removed.after.is_none());
    assert!(
        removed.primary_error.is_some(),
        "the write error stays primary"
    );
    assert!(
        removed.secondary_error.is_some(),
        "the readback error is secondary"
    );
    drop(control);
    drop(stream);
    assert_clean_process();
}
