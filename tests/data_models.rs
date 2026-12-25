//! Module: hex_toolkit.tests.data_models
//! Purpose: Verify MT06 batched UiStream channels, immutable model snapshots, and TextSnapshot sharing.
//! Created: 2026-12-25
//! Architecture: Exercises TreeView row streaming, parallel CPU snapshot filtering and sorting,
//! O(1) SnapshotStore swaps, and off-thread TextBuffer highlighting with revision validation.

#![deny(unsafe_code)]

use hex_toolkit::concurrency::{TaskScope, work};
use hex_toolkit::context::MainContext;
use hex_toolkit::data_models::{
    DEFAULT_STREAM_MAX_BATCH_SIZE, ModelIndexFuture, ModelIndexSnapshot, ModelSnapshot,
    SnapshotStore, StreamClosed, StreamSubscription, TextSnapshot, TextStyleRange, UiStream,
    build_filtered_offload, build_filtered_sorted_offload, build_sorted_offload, filter_rows,
    sort_rows,
};
use hex_toolkit::{
    ColumnListStore, ColumnType, ColumnValue, TextBuffer, TextTagProperties, TreeModel,
    TreeModelFilter, TreeModelSort, TreeView,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const STREAM_ROW_COUNT: usize = 100_000;
const MODEL_SNAPSHOT_ROW_COUNT: usize = 50_000;
const MAX_BATCH_WORK_BUDGET: Duration = Duration::from_millis(4);
const PUMP_TIMEOUT: Duration = Duration::from_secs(5);
const KEYWORD_FONT_WEIGHT: u16 = 700;

#[derive(Clone, Debug, Eq, PartialEq)]
struct TelemetryRow {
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
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    done()
}

fn find_keyword_ranges(snapshot: &TextSnapshot, keyword: &str, tag: &str) -> Vec<TextStyleRange> {
    let text = snapshot.text();
    let tag_arc: Arc<str> = Arc::from(tag);
    let mut ranges = Vec::new();
    let mut offset = 0usize;
    while let Some(pos) = text[offset..].find(keyword) {
        let start_byte = offset + pos;
        let end_byte = start_byte + keyword.len();
        ranges.push(TextStyleRange::new(start_byte, end_byte, tag_arc.clone()));
        offset = end_byte;
    }
    ranges
}

#[test]
fn ui_stream_coalesces_100k_rows_and_closes_on_view_destroy() {
    let context = MainContext::new();
    let tree_view = TreeView::new().expect("create tree view");

    let received = Rc::new(RefCell::new(Vec::<usize>::with_capacity(STREAM_ROW_COUNT)));
    let batch_count = Rc::new(RefCell::new(0usize));
    let max_batch_elapsed = Rc::new(RefCell::new(Duration::ZERO));

    let received_ref = received.clone();
    let batch_count_ref = batch_count.clone();
    let max_elapsed_ref = max_batch_elapsed.clone();

    let stream = tree_view.stream_rows(&context, move |batch: Vec<usize>| {
        let started = Instant::now();
        assert!(batch.len() <= DEFAULT_STREAM_MAX_BATCH_SIZE);
        *batch_count_ref.borrow_mut() += 1;
        received_ref.borrow_mut().extend(batch);
        let elapsed = started.elapsed();
        let mut max_seen = max_elapsed_ref.borrow_mut();
        if elapsed > *max_seen {
            *max_seen = elapsed;
        }
    });
    // Prime the drain future so its waker is registered on context.
    let _ = context.iteration();

    let producer = stream.clone();
    let handle = hex_toolkit::thread!("stream-100k-producer", use producer => {
        for index in 0..STREAM_ROW_COUNT {
            producer.push(index).expect("stream open during push");
        }
    });
    handle.join();

    assert_eq!(stream.pushed_count(), STREAM_ROW_COUNT as u64);
    assert!(pump_until(&context, PUMP_TIMEOUT, || {
        received.borrow().len() == STREAM_ROW_COUNT
    }));

    let rows = received.borrow();
    assert_eq!(rows.len(), STREAM_ROW_COUNT);
    assert_eq!(rows.first().copied(), Some(0));
    assert_eq!(rows.last().copied(), Some(STREAM_ROW_COUNT - 1));
    assert!(rows.windows(2).all(|pair| pair[0] + 1 == pair[1]));

    let batches = *batch_count.borrow();
    assert!(batches >= 1 && batches <= 64, "expected coalesced batches, got {batches}");
    assert!(
        *max_batch_elapsed.borrow() < MAX_BATCH_WORK_BUDGET,
        "batch UI work exceeded 4 ms budget: {:?}",
        *max_batch_elapsed.borrow()
    );

    // Destroying the view immediately closes the stream without needing an extra UI turn.
    tree_view.widget().destroy();
    assert!(stream.is_closed());
    assert_eq!(stream.push(1), Err(StreamClosed));
    assert_eq!(stream.push_batch([2, 3, 4]), Err(StreamClosed));

    // Scoped stream also closes immediately when its TaskScope drops.
    let scope = TaskScope::new();
    let (scoped_stream, scoped_sub) = UiStream::scoped(&context, &scope, |_batch: Vec<u32>| {});
    assert!(scoped_sub.is_active());
    drop(scope);
    assert!(scoped_stream.is_closed());
    assert_eq!(scoped_stream.push(42), Err(StreamClosed));

    // Explicit channel subscription close stops subsequent pushes immediately.
    let (chan_stream, chan_sub) = UiStream::channel(&context, |_batch: Vec<u32>| {});
    assert!(chan_sub.is_active());
    chan_sub.close();
    assert!(chan_sub.is_closed());
    assert!(chan_stream.is_closed());
    assert_eq!(chan_stream.push(7), Err(StreamClosed));
}

#[test]
fn off_thread_model_snapshot_filter_and_sort_swap_in_o1() {
    let raw_rows: Vec<TelemetryRow> = (0..MODEL_SNAPSHOT_ROW_COUNT as u32)
        .map(|id| TelemetryRow {
            id,
            score: (id.wrapping_mul(2_654_435_761)) % 10_000,
            active: id % 4 == 0,
        })
        .collect();
    let snapshot = ModelSnapshot::new_arc(raw_rows);
    assert_eq!(snapshot.len(), MODEL_SNAPSHOT_ROW_COUNT);
    assert!(!snapshot.is_empty());

    // Parallel chunked off-thread filtering on the CPU worker pool.
    let filtered = build_filtered_offload(snapshot.clone(), |row| row.active)
        .wait()
        .expect("offload filter");
    let sync_filtered = filter_rows(&snapshot, |row| row.active);
    assert_eq!(filtered, sync_filtered);
    assert_eq!(filtered.len(), MODEL_SNAPSHOT_ROW_COUNT / 4);
    assert!(filtered.matches_snapshot(&snapshot));

    // Off-thread sorting on the CPU worker pool.
    let sorted = build_sorted_offload(snapshot.clone(), |left, right| {
        left.score.cmp(&right.score).then_with(|| left.id.cmp(&right.id))
    })
    .wait()
    .expect("offload sort");
    assert_eq!(sorted.len(), MODEL_SNAPSHOT_ROW_COUNT);
    let sync_sorted = sort_rows(&snapshot, |left, right| {
        left.score.cmp(&right.score).then_with(|| left.id.cmp(&right.id))
    });
    assert_eq!(sorted, sync_sorted);

    // Combined parallel filter + sort offloaded on the CPU pool.
    let filtered_sorted = build_filtered_sorted_offload(
        snapshot.clone(),
        |row| row.active && row.score < 5_000,
        |left, right| right.score.cmp(&left.score).then_with(|| left.id.cmp(&right.id)),
    )
    .wait()
    .expect("offload filter and sort");
    assert!(!filtered_sorted.is_empty());
    for pair in filtered_sorted.indices().windows(2) {
        let left = snapshot.get(pair[0]).expect("left row");
        let right = snapshot.get(pair[1]).expect("right row");
        assert!(left.active && right.active);
        assert!(left.score >= right.score);
    }

    // O(1) swap into SnapshotStore and generation progression.
    let store = SnapshotStore::new(snapshot.clone());
    let gen0 = store.generation();
    let index_arc = Arc::new(filtered_sorted);
    let swap_start = Instant::now();
    assert!(store.swap_index(index_arc.clone()));
    let swap_elapsed = swap_start.elapsed();
    assert!(
        swap_elapsed < MAX_BATCH_WORK_BUDGET,
        "O(1) swap_index took too long: {swap_elapsed:?}"
    );
    let gen1 = store.generation();
    assert!(gen1 > gen0);
    assert_eq!(store.len(), index_arc.len());

    // Swapping in a newer snapshot clears the old index and rejects stale index installs.
    let next_snapshot = ModelSnapshot::new_arc(vec![TelemetryRow {
        id: 1,
        score: 99,
        active: true,
    }]);
    let previous = store.swap(next_snapshot.clone());
    assert!(Arc::ptr_eq(&previous, &snapshot));
    let gen2 = store.generation();
    assert!(gen2 > gen1);
    assert_eq!(store.len(), 1);
    assert!(!store.swap_index(index_arc));

    // ColumnListStore snapshot export and stale-safe off-thread order apply.
    let list_store = ColumnListStore::new(&[ColumnType::I32]).expect("create list store");
    for value in [30i32, 10, 20] {
        list_store
            .insert_with_values(-1, &[(0, ColumnValue::I32(value))])
            .expect("insert value");
    }
    let exported = list_store.export_snapshot(|cols| match cols.first() {
        Some(ColumnValue::I32(v)) => *v,
        _ => 0,
    });
    let order = build_sorted_offload(exported, |a, b| a.cmp(b))
        .wait()
        .expect("sort column list store snapshot");
    assert!(list_store.apply_order_snapshot(&order).expect("apply order"));
    let mut iter = hex_toolkit::ColumnIter::invalid();
    assert!(list_store.get_iter_first(&mut iter).expect("first iter"));
    assert_eq!(
        match list_store.get_value(&iter, 0).expect("value 0") {
            ColumnValue::I32(v) => v,
            _ => -1,
        },
        10
    );
    // Editing the store invalidates the previous order snapshot cleanly.
    list_store
        .insert_with_values(-1, &[(0, ColumnValue::I32(5))])
        .expect("append value");
    assert!(!list_store.apply_order_snapshot(&order).expect("stale order ignored"));
}

#[test]
fn text_buffer_immutable_snapshot_supports_concurrent_off_thread_highlighting() {
    let context = MainContext::new();
    let initial_text = "fn résumé() {\n    let alpha = 42;\n    fn inner() {}\n}";
    let buffer = TextBuffer::from_text(initial_text).expect("create text buffer");
    let mut keyword_props = TextTagProperties::default();
    keyword_props.font_weight = Some(KEYWORD_FONT_WEIGHT);
    buffer
        .create_tag(Some("keyword"), keyword_props)
        .expect("create keyword tag");

    // Repeated text_snapshot calls at the same revision share the cached Arc in O(1).
    let snap_a = buffer.text_snapshot();
    let snap_b = buffer.text_snapshot();
    assert!(Arc::ptr_eq(&snap_a, &snap_b));
    assert_eq!(snap_a.revision(), buffer.revision());
    assert_eq!(snap_a.text(), initial_text);
    assert_eq!(snap_a.len_bytes(), initial_text.len());
    assert_eq!(snap_a.line_count(), 4);
    assert_eq!(snap_a.line_text(0), Some("fn résumé() {\n"));
    assert_eq!(snap_a.line_text(1), Some("    let alpha = 42;\n"));
    assert_eq!(snap_a.line_text(3), Some("}"));
    assert_eq!(snap_a.byte_to_line_col(0), Some((0, 0)));
    let let_byte = initial_text.find("let").expect("find let");
    assert_eq!(snap_a.byte_to_line_col(let_byte), Some((1, 4)));
    // Mid-UTF-8 byte inside 'é' returns None cleanly.
    let accent_byte = initial_text.find('é').expect("find accented char");
    assert_eq!(snap_a.byte_to_line_col(accent_byte + 1), None);

    // Offload highlighting of snap_a onto the CPU pool while editing the buffer on the UI thread.
    let worker_snap = snap_a.clone();
    let (stale_future, stale_handle) = work(move || {
        let ranges = find_keyword_ranges(&worker_snap, "fn", "keyword");
        (worker_snap.revision(), ranges)
    })
    .into_future();
    stale_handle.detach();

    // Mutate TextBuffer concurrently on the UI thread before the stale highlight result applies.
    let end = buffer.end_iter();
    buffer.insert(end, "\nfn trailing() {}").expect("edit buffer");

    let (stale_rev, stale_ranges) = context
        .wait_future(stale_future, PUMP_TIMEOUT)
        .expect("wait future")
        .expect("worker result");
    assert_eq!(stale_ranges.len(), 2);
    assert!(!buffer
        .apply_style_ranges_for_revision(stale_rev, &stale_ranges)
        .expect("stale revision check"));

    // Taking a fresh snapshot invalidates the cache and returns the updated revision.
    let fresh_snap = buffer.text_snapshot();
    assert!(!Arc::ptr_eq(&snap_a, &fresh_snap));
    assert_eq!(fresh_snap.revision(), buffer.revision());

    let fresh_worker_snap = fresh_snap.clone();
    let (fresh_future, fresh_handle) = work(move || {
        let ranges = find_keyword_ranges(&fresh_worker_snap, "fn", "keyword");
        (fresh_worker_snap.revision(), ranges)
    })
    .into_future();
    fresh_handle.detach();
    let (fresh_rev, fresh_ranges) = context
        .wait_future(fresh_future, PUMP_TIMEOUT)
        .expect("wait fresh future")
        .expect("fresh worker result");
    assert_eq!(fresh_ranges.len(), 3);
    assert!(buffer
        .apply_style_ranges_for_revision(fresh_rev, &fresh_ranges)
        .expect("apply fresh ranges"));

    // Verify highlighted keyword positions received the tag while plain identifiers did not.
    let kw_iter = buffer.iter_at_byte(0).expect("iter at fn");
    assert_eq!(
        buffer
            .effective_properties(kw_iter)
            .expect("keyword properties")
            .font_weight,
        Some(KEYWORD_FONT_WEIGHT)
    );
    let plain_byte = fresh_snap.text().find("alpha").expect("find alpha");
    let plain_iter = buffer.iter_at_byte(plain_byte).expect("iter at alpha");
    assert_eq!(
        buffer
            .effective_properties(plain_iter)
            .expect("plain properties")
            .font_weight,
        None
    );
}

#[test]
fn tree_proxy_models_export_and_swap_snapshots() {
    let source = TreeModel::new();
    source.insert(None, -1, 30i32).expect("insert 30");
    source.insert(None, -1, 10i32).expect("insert 10");
    source.insert(None, -1, 20i32).expect("insert 20");

    let sort_model = TreeModelSort::new(source.clone()).expect("create sort proxy");
    let sort_exported = sort_model
        .export_model_snapshot(|value| *value)
        .expect("export sort snapshot");
    assert_eq!(sort_exported.rows(), &[30, 10, 20]);
    let sort_snap = sort_model.snapshot().expect("capture sort snapshot");
    assert!(sort_model.install_snapshot(sort_snap).expect("swap sort snapshot"));

    let filter_model = TreeModelFilter::new_all(&source, None).expect("create filter proxy");
    let filter_exported = filter_model
        .export_model_snapshot(|value| *value)
        .expect("export filter snapshot");
    assert_eq!(filter_exported.rows(), &[30, 10, 20]);
    let filter_snap = filter_model.snapshot().expect("capture filter snapshot");
    assert_eq!(filter_snap.visible_top_level_indices().indices(), &[0, 1, 2]);
    assert!(filter_model.swap_snapshot(filter_snap).expect("swap filter snapshot"));
}

#[test]
fn send_sync_compile_time_assertions() {
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send_sync::<StreamClosed>();
    assert_send_sync::<StreamSubscription>();
    assert_send_sync::<UiStream<String>>();
    assert_send_sync::<ModelSnapshot<String>>();
    assert_send_sync::<ModelIndexSnapshot>();
    assert_send_sync::<ModelIndexFuture>();
    assert_send_sync::<SnapshotStore<String>>();
    assert_send_sync::<TextSnapshot>();
    assert_send_sync::<TextStyleRange>();
}
