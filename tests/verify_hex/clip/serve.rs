//! Module: hex_toolkit.tests.verify_hex.clip.serve
//! Purpose: Prove owner-side MULTIPLE diagnostics: one immutable report per request with every
//! pair's policy outcome, the pair and direct-payload caps, the bounded report history, and an
//! uncertain pair plus unprocessed suffix after the session connection fails mid-request.
//! Created: 2026-11-30
//! Architecture: The worker owns a test selection; a raw Xvfb requestor writes the pair list
//! and converts MULTIPLE. The failure case runs the session through the support relay, which
//! stops forwarding replies after a counted allowance so one pair's barrier fails.

use crate::hex_clip_support::{
    Relay, SelectionPeer, claim, run, session_worker, wait, words, worker_atom,
};
use hex_toolkit::selection_data::SelectionFormat;
use hex_toolkit::x11::X11PropertyData;
use hex_toolkit::x11_selection::{
    X11_MULTIPLE_SERVE_MAX_DIRECT_BYTES, X11_MULTIPLE_SERVE_MAX_PAIRS, X11_MULTIPLE_SERVE_REPORTS,
    X11MultipleServeOutcome, X11MultipleServeRefusal, X11MultipleServeReply,
    X11SelectionLargeTarget, X11SelectionNotice, X11SelectionOffer, X11SelectionOperation,
    X11SelectionPayload, X11SelectionReply, X11SelectionWorker,
};
use std::sync::Arc;

const SELECTION: &str = "HEX_CLIP_SERVE_SELECTION";
const TEXT: &str = "UTF8_STRING";
const LARGE: &str = "HEX_CLIP_SERVE_LARGE";
const BIG: &str = "HEX_CLIP_SERVE_BIG";
const SMALL: &str = "HEX_CLIP_SERVE_SMALL";
const UNOFFERED: &str = "HEX_CLIP_SERVE_UNOFFERED";
const DIRECT_LIMIT: usize = 16_384;

fn target(worker: &X11SelectionWorker, name: &str, bytes: &[u8]) -> X11SelectionLargeTarget {
    let atom = worker_atom(worker, name);
    X11SelectionLargeTarget {
        target: atom,
        property_type: atom,
        data: X11SelectionPayload::new(SelectionFormat::Bits8, bytes).unwrap(),
    }
}

/// Write the pair list into control and convert MULTIPLE; returns the rewritten list.
fn request_multiple(
    requestor: &mut SelectionPeer,
    control: &str,
    pairs: &[u32],
) -> Option<Vec<u32>> {
    let control_atom = requestor.atom(control);
    let pair_type = requestor.atom("ATOM_PAIR");
    requestor
        .connection
        .change_property(
            requestor.window,
            control_atom,
            pair_type,
            &X11PropertyData::from_words(pairs.to_vec()).unwrap(),
        )
        .unwrap();
    let notify = requestor.convert(SELECTION, "MULTIPLE", control)?;
    notify.property?;
    let (_, _, list) = requestor.take(control_atom.id())?;
    Some(words(&list))
}

fn outcomes(
    report: &hex_toolkit::x11_selection::X11MultipleServeReport,
) -> Vec<X11MultipleServeOutcome> {
    report.pairs.iter().map(|pair| pair.outcome).collect()
}

#[test]
fn served_multiple_reports_every_pair_policy_outcome_in_order() {
    let worker = session_worker();
    let offer = X11SelectionOffer::new_large(vec![
        target(&worker, TEXT, b"small"),
        target(&worker, LARGE, &vec![3; 40_000]),
    ])
    .unwrap();
    assert!(claim(&worker, SELECTION, Arc::new(offer)));
    let mut requestor = SelectionPeer::open();
    let p: Vec<u32> = (0..4)
        .map(|index| requestor.atom(&format!("HEX_CLIP_SERVE_P{index}")).id())
        .collect();
    let control = requestor.atom("HEX_CLIP_SERVE_CONTROL").id();
    let text = requestor.atom(TEXT).id();
    let private = requestor.atom("_HEX_TOOLKIT_SELECTION").id();
    let pairs = vec![
        text,
        p[0],
        requestor.atom(LARGE).id(),
        p[1],
        requestor.atom(UNOFFERED).id(),
        p[2],
        text,
        p[0],
        requestor.atom("TIMESTAMP").id(),
        p[0],
        requestor.atom("MULTIPLE").id(),
        p[3],
        text,
        control,
        text,
        private,
    ];
    let list = request_multiple(&mut requestor, "HEX_CLIP_SERVE_CONTROL", &pairs).unwrap();
    let mut expected = pairs.clone();
    for index in [5, 7, 9, 11, 13, 15] {
        expected[index] = 0;
    }
    assert_eq!(list, expected, "refused pairs carry None in place");
    let reports = worker.served_multiple();
    let report = reports.last().expect("a served report");
    assert_eq!(
        (report.requestor, report.control, report.time_ms),
        (requestor.window.id(), control, 0)
    );
    assert_eq!(report.selection, requestor.atom(SELECTION).id());
    use X11MultipleServeRefusal as Refusal;
    assert_eq!(
        outcomes(report),
        vec![
            X11MultipleServeOutcome::Direct { bytes: 5 },
            X11MultipleServeOutcome::Incremental,
            X11MultipleServeOutcome::Refused(Refusal::Unavailable),
            X11MultipleServeOutcome::Refused(Refusal::Duplicate),
            X11MultipleServeOutcome::Refused(Refusal::Alias),
            X11MultipleServeOutcome::Refused(Refusal::Nested),
            X11MultipleServeOutcome::Refused(Refusal::Control),
            X11MultipleServeOutcome::Refused(Refusal::Private),
        ]
    );
    assert_eq!(
        (report.processed().len(), report.unprocessed().len()),
        (8, 0)
    );
    assert_eq!(report.reply, X11MultipleServeReply::Written);
    assert!(report.pairs[0].outcome.converted() && report.pairs[1].outcome.converted());
    assert!(
        report.pairs[2..]
            .iter()
            .all(|pair| !pair.outcome.converted())
    );
    assert_eq!(requestor.take(p[0]).unwrap().2, b"small");
}

#[test]
fn served_multiple_caps_pairs_and_direct_payload_and_bounds_its_history() {
    let worker = session_worker();
    let offer = X11SelectionOffer::new_large(vec![
        target(&worker, BIG, &vec![1; DIRECT_LIMIT]),
        target(&worker, SMALL, b"s"),
        target(&worker, LARGE, &vec![2; 40_000]),
    ])
    .unwrap();
    assert!(claim(&worker, SELECTION, Arc::new(offer)));
    let mut requestor = SelectionPeer::open();
    let big = requestor.atom(BIG).id();
    let small = requestor.atom(SMALL).id();
    let large = requestor.atom(LARGE).id();
    let unoffered = requestor.atom(UNOFFERED).id();
    let fitting = X11_MULTIPLE_SERVE_MAX_DIRECT_BYTES / DIRECT_LIMIT;
    let total = X11_MULTIPLE_SERVE_MAX_PAIRS + 2;
    let mut targets = vec![big; fitting - 1];
    targets.extend([large, big, small]);
    targets.resize(X11_MULTIPLE_SERVE_MAX_PAIRS, unoffered);
    targets.extend([small, small]);
    let pairs: Vec<u32> = targets
        .iter()
        .enumerate()
        .flat_map(|(index, target)| {
            [
                *target,
                requestor.atom(&format!("HEX_CLIP_CAP_P{index}")).id(),
            ]
        })
        .collect();
    assert_eq!(pairs.len(), total * 2);
    let list = request_multiple(&mut requestor, "HEX_CLIP_CAP_CONTROL", &pairs).unwrap();
    let report = worker.served_multiple().last().cloned().unwrap();
    let outcomes = outcomes(&report);
    assert!(outcomes[..fitting - 1].iter().all(|outcome| *outcome
        == X11MultipleServeOutcome::Direct {
            bytes: DIRECT_LIMIT
        }));
    assert_eq!(outcomes[fitting - 1], X11MultipleServeOutcome::Incremental);
    assert_eq!(
        outcomes[fitting],
        X11MultipleServeOutcome::Direct {
            bytes: DIRECT_LIMIT
        },
        "INCR children do not spend the direct budget"
    );
    assert_eq!(
        outcomes[fitting + 1],
        X11MultipleServeOutcome::Refused(X11MultipleServeRefusal::PayloadLimit)
    );
    assert_eq!(
        &outcomes[X11_MULTIPLE_SERVE_MAX_PAIRS..],
        &[X11MultipleServeOutcome::Refused(X11MultipleServeRefusal::PairLimit); 2]
    );
    assert_eq!(list[2 * (fitting + 1) + 1], 0);
    assert_eq!(list[2 * X11_MULTIPLE_SERVE_MAX_PAIRS + 1], 0);

    let kept = Arc::clone(&report);
    for index in 0..X11_MULTIPLE_SERVE_REPORTS {
        let control = format!("HEX_CLIP_HISTORY_C{index}");
        let child = requestor.atom("HEX_CLIP_H").id();
        assert!(request_multiple(&mut requestor, &control, &[small, child]).is_some());
    }
    let history = worker.served_multiple();
    assert_eq!(history.len(), X11_MULTIPLE_SERVE_REPORTS);
    assert!(
        history.iter().all(|report| !Arc::ptr_eq(report, &kept)),
        "the oldest report left the bounded history"
    );
    let controls: Vec<u32> = history.iter().map(|report| report.control).collect();
    let expected: Vec<u32> = (0..X11_MULTIPLE_SERVE_REPORTS)
        .map(|index| requestor.atom(&format!("HEX_CLIP_HISTORY_C{index}")).id())
        .collect();
    assert_eq!(controls, expected);
    assert_eq!(kept.pairs.len(), total, "a kept report never changes");
    assert!(matches!(
        run(&worker, X11SelectionOperation::Close),
        X11SelectionReply::Closed(report) if report.served_multiple.len() == X11_MULTIPLE_SERVE_REPORTS
    ));
    assert_eq!(
        worker.served_multiple().len(),
        X11_MULTIPLE_SERVE_REPORTS,
        "reports stay readable after the worker stopped"
    );
}

#[test]
fn served_multiple_reports_an_uncertain_pair_and_unprocessed_suffix_after_connection_loss() {
    let (worker, relay) = Relay::worker();
    let notices = worker.notices();
    let deferred: Vec<_> = (0..3)
        .map(|index| worker_atom(&worker, &format!("HEX_CLIP_LOSS_T{index}")))
        .collect();
    let selection = worker_atom(&worker, SELECTION);
    let time_ms = match run(&worker, X11SelectionOperation::ServerTime) {
        X11SelectionReply::ServerTime(time) => time,
        other => panic!("time: {other:?}"),
    };
    let offer = Arc::new(X11SelectionOffer::new_deferred(deferred.clone()).unwrap());
    assert!(matches!(
        run(
            &worker,
            X11SelectionOperation::Claim {
                selection,
                offer,
                time_ms
            }
        ),
        X11SelectionReply::Claimed(report) if report.confirmed
    ));
    let mut requestor = SelectionPeer::open();
    let pairs: Vec<u32> = deferred
        .iter()
        .enumerate()
        .flat_map(|(index, target)| {
            [
                target.id(),
                requestor.atom(&format!("HEX_CLIP_LOSS_P{index}")).id(),
            ]
        })
        .collect();
    let control = requestor.atom("HEX_CLIP_LOSS_CONTROL");
    let pair_type = requestor.atom("ATOM_PAIR");
    requestor
        .connection
        .change_property(
            requestor.window,
            control,
            pair_type,
            &X11PropertyData::from_words(pairs.clone()).unwrap(),
        )
        .unwrap();
    let selection_atom = requestor.atom(SELECTION);
    let multiple = requestor.atom("MULTIPLE");
    requestor
        .connection
        .convert_selection(requestor.window, selection_atom, multiple, Some(control), 0)
        .unwrap();
    requestor.connection.synchronize().unwrap();
    let serial = match wait(&mut Box::pin(notices.next())) {
        Some(X11SelectionNotice::Request(request)) => {
            assert_eq!(request.targets, deferred);
            request.serial
        }
        other => panic!("deferred MULTIPLE notice: {other:?}"),
    };
    // The control list read and the first pair's barrier pass; the second barrier stalls.
    relay.allow_replies(2);
    let values = deferred
        .iter()
        .map(|target| X11SelectionLargeTarget {
            target: *target,
            property_type: *target,
            data: X11SelectionPayload::new(SelectionFormat::Bits8, b"v").unwrap(),
        })
        .collect();
    let mut answer = worker
        .submit(X11SelectionOperation::Answer { serial, values })
        .unwrap();
    assert!(
        wait(&mut answer).is_err(),
        "the answer fails with the connection"
    );
    // A later job fails with the terminal error only after the worker published its reports.
    if let Ok(mut after) = worker.submit(X11SelectionOperation::ServerTime) {
        assert!(wait(&mut after).is_err());
    }
    let reports = worker.served_multiple();
    let report = reports.last().expect("a report survives the failure");
    assert_eq!(
        outcomes(report),
        vec![
            X11MultipleServeOutcome::Direct { bytes: 1 },
            X11MultipleServeOutcome::Uncertain,
            X11MultipleServeOutcome::Unprocessed,
        ]
    );
    assert_eq!(report.processed().len(), 2, "the decided prefix");
    assert_eq!(report.unprocessed().len(), 1, "the untouched suffix");
    assert_eq!(report.reply, X11MultipleServeReply::NotWritten);
    relay.close();
}
