//! Module: hex_toolkit.tests.verify_hex.ab.pulse_reports
//! Purpose: Prove owned PulseAudio stream-move receipts and endpoint-command reports: before,
//! target and after observations, attempted/acknowledged flags, original and readback errors,
//! default names and invalidated restoration journals.
//! Created: 2026-12-04
//! Architecture: The hex2-h02 FakePactl server behind the injectable command runner; refused
//! verbs and ignored writes reach the failed and uncertain paths. No real server is contacted.

use crate::hex_h02_support::{
    CARD_SINK_INDEX, CARD_SINK_NAME, FakeServer, PLAYBACK_STREAM_INDEX, SINK_INDEX, SINK_NAME,
    done, fake,
};
use hex_toolkit::ChannelPosition::FrontLeft;
use hex_toolkit::{
    PulseApplicationStream, PulseAudioAdapter, PulseEndpoint, PulseEndpointCommand,
    PulseEndpointDirection, PulseError,
};

fn endpoint(adapter: &PulseAudioAdapter, name: &str) -> PulseEndpoint {
    done(adapter.discover_endpoints_async(PulseEndpointDirection::Playback))
        .unwrap()
        .into_iter()
        .find(|item| item.id.name() == name)
        .unwrap()
}

fn stream(adapter: &PulseAudioAdapter) -> PulseApplicationStream {
    done(adapter.discover_application_streams_async(PulseEndpointDirection::Playback))
        .unwrap()
        .remove(0)
}

#[test]
fn stream_move_receipts_keep_before_target_after_and_uncertain_effects() {
    let (runner, adapter) = fake(FakeServer::standard());
    let moved = stream(&adapter);
    assert_eq!(moved.endpoint_index, SINK_INDEX);
    let target = endpoint(&adapter, CARD_SINK_NAME).id;
    let receipt = done(adapter.move_application_stream_receipt_async(&moved.id, &target)).unwrap();
    assert_eq!(receipt.before.as_ref().unwrap().endpoint_index, SINK_INDEX);
    assert_eq!(receipt.target.as_ref().unwrap().id, target);
    assert!(receipt.attempted && receipt.acknowledged && receipt.applied());
    assert_eq!(
        receipt.after.as_ref().unwrap().endpoint_index,
        CARD_SINK_INDEX
    );
    assert!(receipt.error.is_none() && receipt.readback_error.is_none());
    assert_eq!(
        receipt.after.as_ref().unwrap().id.index(),
        PLAYBACK_STREAM_INDEX
    );
    let home = endpoint(&adapter, SINK_NAME).id;
    runner.server().ignore_writes = true;
    let ignored = done(adapter.move_application_stream_receipt_async(&moved.id, &home)).unwrap();
    assert!(ignored.acknowledged, "pactl acknowledged the command");
    assert_eq!(ignored.error, Some(PulseError::ReadbackMismatch));
    assert_eq!(
        ignored.after.as_ref().unwrap().endpoint_index,
        CARD_SINK_INDEX
    );
    assert!(
        ignored.uncertain() && !ignored.applied(),
        "no rollback is claimed"
    );
    runner.server().ignore_writes = false;
    runner.server().refuse.push("move-sink-input".into());
    let refused = done(adapter.move_application_stream_receipt_async(&moved.id, &home)).unwrap();
    assert!(refused.attempted && !refused.acknowledged);
    assert!(
        refused.error.is_some(),
        "the original command error is kept"
    );
    assert!(
        refused.after.is_some() != refused.readback_error.is_some(),
        "the stream is read back after a failed attempt and its outcome kept separately"
    );
    assert!(refused.uncertain());
    runner.server().refuse.clear();
    runner.server().sink_inputs.clear();
    let gone = done(adapter.move_application_stream_receipt_async(&moved.id, &home)).unwrap();
    assert!(!gone.attempted && gone.before.is_none());
    assert!(
        gone.error.is_some(),
        "a vanished stream is refused before the command"
    );
}

#[test]
fn endpoint_reports_keep_before_after_flags_default_and_journal_invalidation() {
    let (runner, adapter) = fake(FakeServer::standard());
    let sink = endpoint(&adapter, SINK_NAME).id;
    let mute = PulseEndpointCommand::SetChannelMuted {
        channel: FrontLeft,
        muted: true,
    };
    let report = done(adapter.apply_endpoint_report_async(&sink, &mute)).unwrap();
    assert!(report.attempted && report.acknowledged && report.error.is_none());
    assert_ne!(report.before.as_ref().unwrap().channels[0].raw_volume, 0);
    let after = report.after.as_ref().unwrap();
    assert_eq!(after.channels[0].raw_volume, 0);
    assert_eq!(
        after.software_mutes.len(),
        1,
        "the journal recorded the restore target"
    );
    assert!(report.default_name.is_some() && !report.restoration_invalidated);
    runner.server().refuse.push("set-sink-volume".into());
    let unmute = PulseEndpointCommand::SetChannelMuted {
        channel: FrontLeft,
        muted: false,
    };
    let restore = done(adapter.apply_endpoint_report_async(&sink, &unmute)).unwrap();
    assert!(restore.attempted && !restore.acknowledged);
    assert!(
        restore.error.is_some(),
        "the primary command error survives"
    );
    assert!(
        restore.restoration_invalidated,
        "a failed attempt clears the journal"
    );
    assert!(
        restore.after.is_some() || !restore.secondary_errors.is_empty(),
        "the post-attempt read is kept or its failure recorded as secondary"
    );
    runner.server().refuse.clear();
    let sink = endpoint(&adapter, SINK_NAME).id;
    let default =
        done(adapter.apply_endpoint_report_async(&sink, &PulseEndpointCommand::SetDefault))
            .unwrap();
    assert_eq!(default.default_name.as_deref(), Some(SINK_NAME));
    runner.server().sinks.retain(|item| item.name != SINK_NAME);
    let vanished = done(adapter.apply_endpoint_report_async(&sink, &unmute)).unwrap();
    assert!(!vanished.attempted && vanished.before.is_none());
    assert!(
        vanished.error.is_some(),
        "a vanished endpoint is refused before any write"
    );
    assert!(vanished.restoration_invalidated);
}
