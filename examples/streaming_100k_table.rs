//! Module: hex_toolkit.examples.streaming_100k_table
//! Purpose: Demonstrate 100k-row TreeView streaming, off-thread filter/sort, and O(1) SnapshotStore swap.
//! Created: 2026-12-25
//! Architecture: Streams 100,000 rows from a background producer into TreeView::stream_rows in
//! bounded batches, offloads parallel filtering and sorting via build_filtered_sorted_offload,
//! and installs the resulting ModelIndexSnapshot in O(1) into SnapshotStore.

#![deny(unsafe_code)]

use hex_toolkit::TreeView;
use hex_toolkit::context::MainContext;
use hex_toolkit::data_models::{
    DEFAULT_STREAM_MAX_BATCH_SIZE, build_filtered_sorted_offload,
};
use hex_toolkit::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const TOTAL_ROWS: usize = 100_000;
const PRODUCER_CHUNK_SIZE: usize = 2_000;
const SCORE_MODULO: u32 = 10_000;
const SCORE_MULTIPLIER: u32 = 2_654_435_761;
const ACTIVE_STRIDE: u32 = 4;
const HIGH_SCORE_CUTOFF: u32 = 7_500;
const PUMP_SLEEP_MS: u64 = 1;
const STREAM_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Eq, PartialEq)]
struct MetricRow {
    id: u32,
    score: u32,
    active: bool,
}

fn pump_until(context: &MainContext, timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let polled = context.iteration().map_or(0, |report| report.polled);
        if done() {
            return true;
        }
        if polled == 0 {
            std::thread::sleep(Duration::from_millis(PUMP_SLEEP_MS));
        }
    }
    done()
}

fn main() {
    let context = MainContext::new();
    let tree_view = TreeView::new().expect("create tree view");

    let collected = Rc::new(RefCell::new(Vec::<MetricRow>::with_capacity(TOTAL_ROWS)));
    let batches = Rc::new(RefCell::new(0usize));
    let collected_ref = collected.clone();
    let batches_ref = batches.clone();

    let stream = tree_view.stream_rows(&context, move |batch: Vec<MetricRow>| {
        assert!(batch.len() <= DEFAULT_STREAM_MAX_BATCH_SIZE);
        *batches_ref.borrow_mut() += 1;
        collected_ref.borrow_mut().extend(batch);
    });
    let _ = context.iteration();

    let producer = stream.clone();
    let producer_handle = thread!("table-100k-producer", use producer => {
        let mut next_id = 0usize;
        while next_id < TOTAL_ROWS {
            let end = (next_id + PRODUCER_CHUNK_SIZE).min(TOTAL_ROWS);
            let chunk = (next_id..end).map(|idx| {
                let id = idx as u32;
                MetricRow {
                    id,
                    score: id.wrapping_mul(SCORE_MULTIPLIER) % SCORE_MODULO,
                    active: id % ACTIVE_STRIDE == 0,
                }
            });
            producer.push_batch(chunk).expect("stream open during push");
            next_id = end;
        }
    });
    producer_handle.join();

    assert!(pump_until(&context, STREAM_TIMEOUT, || {
        collected.borrow().len() == TOTAL_ROWS
    }));

    let rows = std::mem::take(&mut *collected.borrow_mut());
    let snapshot = ModelSnapshot::new_arc(rows);
    let store = SnapshotStore::new(snapshot.clone());

    let filtered_sorted = build_filtered_sorted_offload(
        snapshot.clone(),
        |row| row.active && row.score >= HIGH_SCORE_CUTOFF,
        |left, right| right.score.cmp(&left.score).then_with(|| left.id.cmp(&right.id)),
    )
    .wait()
    .expect("off-thread filter and sort");

    let index_arc = Arc::new(filtered_sorted);
    let installed = store.swap_index(index_arc.clone());
    assert!(installed);

    let top_row = index_arc.resolve(&snapshot, 0).expect("top ranked row");
    println!(
        "streaming_100k_table: streamed={} batches={} visible={} generation={} top_id={} top_score={}",
        TOTAL_ROWS,
        *batches.borrow(),
        store.len(),
        store.generation(),
        top_row.id,
        top_row.score,
    );

    tree_view.widget().destroy();
    assert!(stream.is_closed());
}
