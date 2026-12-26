//! Module: hex_toolkit.tests.vm01_transfer_core
//! Purpose: Verify VM01 non-starving priority queue drain, O(1)-RAM 4 GiB AsyncPipeStream,
//! lazy ClipboardBackend streaming, and Wayland wl_data_device DnD alongside X11 XDND.
//! Created: 2026-12-25
//! Architecture: Exercises AsyncPipeStream, PriorityPipeScheduler, Clipboard streaming APIs,
//! and gdk_drag Wayland action/protocol conversions without unsafe code.

#![deny(unsafe_code)]

use hex_toolkit::clipboard::{
    AsyncPipeStream, ClipboardBackend, ClipboardFuture, ClipboardRuntime, ClipboardServer,
    PIPE_CHUNK_BYTES, PipeDirection, PriorityPipeScheduler,
};
use hex_toolkit::context::MainContext;
use hex_toolkit::gdk_desktop::GdkDisplay;
#[cfg(target_os = "linux")]
use hex_toolkit::gdk_drag::{
    GdkDragAction, GdkDragActions, GdkDragProtocol, gdk_actions_to_wayland, wayland_action_to_gdk,
    wayland_actions_to_gdk,
};
use hex_toolkit::selection_data::{SelectionData, SelectionFormat, SelectionTarget};
#[cfg(target_os = "linux")]
use hex_toolkit::{
    WL_DND_ACTION_ASK, WL_DND_ACTION_COPY, WL_DND_ACTION_MOVE, WL_DND_ACTION_NONE, WaylandDndEvent,
};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Read;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const FOUR_GIB_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const STRESS_ROUNDS: usize = 50;
const MAX_RSS_DELTA_BYTES: u64 = 4 * 1024 * 1024;
const MAX_UI_LATENCY_US: u128 = 500;

struct PatternReader {
    remaining: u64,
    seed: u8,
}

impl PatternReader {
    fn new(total_bytes: u64, seed: u8) -> Self {
        Self {
            remaining: total_bytes,
            seed,
        }
    }
}

impl Read for PatternReader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 || buf.is_empty() {
            return Ok(0);
        }
        let n = (buf.len() as u64).min(self.remaining) as usize;
        buf[..n].fill(self.seed);
        self.remaining -= n as u64;
        Ok(n)
    }
}

fn current_rss_bytes() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident_pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(resident_pages.saturating_mul(4096))
}

#[test]
fn async_pipe_stream_streams_4gb_with_o1_ram_and_low_ui_latency() {
    let rss_before = current_rss_bytes().unwrap_or(0);
    let (mut reader, writer) = AsyncPipeStream::pipe_pair().expect("create non-blocking pipe pair");
    assert_eq!(reader.direction(), PipeDirection::Read);
    assert_eq!(writer.direction(), PipeDirection::Write);

    let pattern_byte = 0x5Au8;
    let pump = writer.pump_from_reader_background(Box::new(PatternReader::new(
        FOUR_GIB_BYTES,
        pattern_byte,
    )));

    let mut buf = vec![0u8; PIPE_CHUNK_BYTES];
    let mut total_read = 0u64;
    let mut max_rss_seen = rss_before;
    let mut ui_probe_max_us = 0u128;
    let mut chunks = 0u64;

    loop {
        let n = reader
            .read_chunk(&mut buf, Duration::from_secs(10))
            .expect("read 4 GiB chunk cleanly");
        if n == 0 {
            break;
        }
        assert_eq!(buf[0], pattern_byte);
        assert_eq!(buf[n - 1], pattern_byte);
        total_read += n as u64;
        chunks += 1;

        if chunks % 4096 == 0 {
            let ui_start = Instant::now();
            let _ = reader.bytes_transferred();
            ui_probe_max_us = ui_probe_max_us.max(ui_start.elapsed().as_micros());
            if let Some(rss) = current_rss_bytes() {
                max_rss_seen = max_rss_seen.max(rss);
            }
        }
    }

    drop(pump);
    assert_eq!(total_read, FOUR_GIB_BYTES);
    assert_eq!(reader.bytes_transferred(), FOUR_GIB_BYTES);

    let rss_delta = max_rss_seen.saturating_sub(rss_before);
    assert!(
        rss_delta < MAX_RSS_DELTA_BYTES,
        "4 GiB stream must stay in O(1) RAM (< 4 MiB RSS delta), observed {rss_delta} bytes"
    );
    assert!(
        ui_probe_max_us < MAX_UI_LATENCY_US,
        "UI latency must stay under 500 us during 4 GiB stream, observed {ui_probe_max_us} us"
    );
}

#[test]
fn priority_pipe_scheduler_drains_display_bursts_first_across_50_rounds_and_handles_epipe() {
    let mut scheduler = PriorityPipeScheduler::new();

    for round in 0..STRESS_ROUNDS {
        let generation = (round as u64) + 1;
        let payload_bytes: u64 = 512 * 1024;
        let (mut good_reader, good_writer) = AsyncPipeStream::pipe_pair().expect("good pipe");
        let (broken_reader, broken_writer) = AsyncPipeStream::pipe_pair().expect("broken pipe");

        // Drop one peer immediately to simulate an abrupt compositor/client EPIPE disconnect.
        drop(broken_reader);

        scheduler.enqueue(
            generation,
            good_writer,
            Box::new(PatternReader::new(payload_bytes, (round as u8).wrapping_add(1))),
        );
        scheduler.enqueue(
            generation,
            broken_writer,
            Box::new(PatternReader::new(payload_bytes, 0xEE)),
        );

        let pending_display = Arc::new(AtomicUsize::new(12));
        let mut drained_total = 0usize;
        let mut received = 0u64;
        let mut read_buf = vec![0u8; PIPE_CHUNK_BYTES];
        let mut saw_epipe_retire = false;
        let mut max_turn_us = 0u128;

        while scheduler.active_count() > 0 || received < payload_bytes {
            pending_display.fetch_add(4, Ordering::Relaxed);
            let turn_start = Instant::now();
            let report = scheduler.pump_step_with_priority(
                || {
                    let avail = pending_display.swap(0, Ordering::AcqRel);
                    avail.min(8)
                },
                4,
            );
            max_turn_us = max_turn_us.max(turn_start.elapsed().as_micros());
            drained_total += report.display_events_drained;
            if report.failed_pumps > 0 {
                saw_epipe_retire = true;
            }
            assert_eq!(
                pending_display.load(Ordering::Acquire),
                0,
                "display events must be completely drained before returning"
            );

            while let Ok(Some(n)) = good_reader.try_read(&mut read_buf) {
                if n == 0 {
                    break;
                }
                received += n as u64;
            }
        }

        assert_eq!(received, payload_bytes, "round {round} lost streamed bytes");
        assert!(saw_epipe_retire, "round {round} must cleanly retire EPIPE slot");
        assert!(drained_total >= 16, "round {round} must prioritize display drains");
        assert!(
            max_turn_us < 10_000,
            "priority pump turn must remain non-blocking, observed {max_turn_us} us"
        );
    }

    // Verify generation cancellation retires active pumps cleanly.
    let (_hold_reader, hold_writer) = AsyncPipeStream::pipe_pair().expect("cancel pipe");
    scheduler.enqueue(999, hold_writer, Box::new(PatternReader::new(FOUR_GIB_BYTES, 0x33)));
    assert_eq!(scheduler.active_count(), 1);
    scheduler.cancel_generation(999);
    assert_eq!(scheduler.active_count(), 0);
}

#[derive(Default)]
struct LazyMockBackend {
    server: RefCell<Option<ClipboardServer>>,
    claim_count: Arc<AtomicUsize>,
    stream_write_rx: Arc<Mutex<VecDeque<(String, AsyncPipeStream)>>>,
}

impl ClipboardBackend for LazyMockBackend {
    fn owns(&self, _selection: SelectionTarget) -> ClipboardFuture<bool> {
        let owned = self.server.borrow().is_some();
        Box::pin(async move { Ok(owned) })
    }

    fn claim(&self, _selection: SelectionTarget, server: ClipboardServer) -> ClipboardFuture<bool> {
        self.claim_count.fetch_add(1, Ordering::Relaxed);
        self.server.replace(Some(server));
        Box::pin(async { Ok(true) })
    }

    fn release(&self, _selection: SelectionTarget) -> ClipboardFuture<()> {
        self.server.take();
        Box::pin(async { Ok(()) })
    }

    fn set_store_targets(
        &self,
        _selection: SelectionTarget,
        _targets: Option<Vec<SelectionTarget>>,
    ) -> ClipboardFuture<()> {
        Box::pin(async { Ok(()) })
    }

    fn request(
        &self,
        _selection: SelectionTarget,
        target: SelectionTarget,
    ) -> ClipboardFuture<SelectionData> {
        let srv = self.server.borrow().clone();
        Box::pin(async move {
            let srv = srv.ok_or_else(|| {
                hex_toolkit::ToolkitError::new(
                    hex_toolkit::ErrorDomain::Native,
                    hex_toolkit::ErrorKind::Unavailable,
                    "mock: empty",
                )
            })?;
            (srv.get)(&target)
        })
    }

    fn targets(&self, _selection: SelectionTarget) -> ClipboardFuture<Vec<SelectionTarget>> {
        let targets = self
            .server
            .borrow()
            .as_ref()
            .map(|s| s.targets.clone())
            .unwrap_or_default();
        Box::pin(async move { Ok(targets) })
    }

    fn store(&self, _targets: Vec<SelectionTarget>) -> ClipboardFuture<()> {
        Box::pin(async { Ok(()) })
    }

    fn write_stream(
        &self,
        _selection: SelectionTarget,
        target: SelectionTarget,
    ) -> ClipboardFuture<AsyncPipeStream> {
        let q = self.stream_write_rx.clone();
        Box::pin(async move {
            let (reader, writer) = AsyncPipeStream::pipe_pair()?;
            if let Ok(mut guard) = q.lock() {
                guard.push_back((target.name().to_owned(), reader));
            }
            Ok(writer)
        })
    }
}

#[test]
fn clipboard_lazy_stream_claim_does_zero_work_and_streams_on_paste() {
    let ctx = MainContext::new();
    let backend = Rc::new(LazyMockBackend::default());
    let runtime = ClipboardRuntime::new(ctx, backend.clone());
    let display = GdkDisplay::new("vm01-display").expect("display");
    let clipboard = runtime.get_default(&display).expect("clipboard");

    let open_calls = Arc::new(AtomicUsize::new(0));
    let open_calls_ref = open_calls.clone();
    let payload_size = 2 * 1024 * 1024u64;
    let target = SelectionTarget::new("application/octet-stream").expect("target");

    let claimed = clipboard
        .wait(clipboard.set_with_stream(
            vec![target.clone()],
            Arc::new(move |_| {
                open_calls_ref.fetch_add(1, Ordering::Relaxed);
                Ok(Box::new(PatternReader::new(payload_size, 0xAB)) as Box<dyn Read + Send>)
            }),
            None,
        ))
        .expect("claim lazy stream");
    assert!(claimed);
    assert_eq!(
        open_calls.load(Ordering::Relaxed),
        0,
        "Ctrl+C manifest claim must NOT read any payload bytes eagerly"
    );

    let mut stream = clipboard
        .wait(clipboard.open_read_stream(target.clone()))
        .expect("open lazy read stream");
    assert_eq!(open_calls.load(Ordering::Relaxed), 1);

    let bytes = stream
        .read_to_vec_bounded((payload_size as usize) + 1024, Duration::from_secs(5))
        .expect("drain lazy stream");
    assert_eq!(bytes.len() as u64, payload_size);
    assert!(bytes.iter().all(|&b| b == 0xAB));

    // Also verify write_stream pipe handoff.
    let mut writer = clipboard
        .wait(clipboard.write_stream(target))
        .expect("open write stream");
    let (mime, mut peer_reader) = backend
        .stream_write_rx
        .lock()
        .unwrap()
        .pop_front()
        .expect("peer stream reader");
    assert_eq!(mime, "application/octet-stream");
    let wrote = writer
        .write_chunk(b"vm01-stream-ok", Duration::from_secs(1))
        .expect("write chunk");
    assert_eq!(wrote, 14);
    drop(writer);
    let received = peer_reader
        .read_to_vec_bounded(1024, Duration::from_secs(1))
        .expect("read written chunk");
    assert_eq!(received, b"vm01-stream-ok");
    let _ = SelectionFormat::Bits8;
}

#[cfg(target_os = "linux")]
#[test]
fn wayland_dnd_protocol_and_action_conversions_coexist_with_xdnd() {
    assert_ne!(GdkDragProtocol::Wayland, GdkDragProtocol::Xdnd);
    assert_ne!(GdkDragProtocol::Wayland, GdkDragProtocol::RootWindow);

    let actions = GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move, GdkDragAction::Ask]);
    let wl_bits = gdk_actions_to_wayland(actions);
    assert_eq!(wl_bits, WL_DND_ACTION_COPY | WL_DND_ACTION_MOVE | WL_DND_ACTION_ASK);

    let roundtrip = wayland_actions_to_gdk(wl_bits);
    assert!(roundtrip.contains(GdkDragAction::Copy));
    assert!(roundtrip.contains(GdkDragAction::Move));
    assert!(roundtrip.contains(GdkDragAction::Ask));
    assert!(!roundtrip.contains(GdkDragAction::Link));

    assert_eq!(wayland_action_to_gdk(WL_DND_ACTION_NONE), None);
    assert_eq!(wayland_action_to_gdk(WL_DND_ACTION_COPY), Some(GdkDragAction::Copy));
    assert_eq!(wayland_action_to_gdk(WL_DND_ACTION_MOVE), Some(GdkDragAction::Move));
    assert_eq!(wayland_action_to_gdk(WL_DND_ACTION_ASK), Some(GdkDragAction::Ask));

    let events = [
        WaylandDndEvent::Enter {
            window_id: 42,
            serial: 7,
            x: 10.5,
            y: 20.25,
            mimes: vec!["text/uri-list".to_owned()],
            source_actions: WL_DND_ACTION_COPY,
            selected_action: WL_DND_ACTION_COPY,
        },
        WaylandDndEvent::Motion {
            window_id: 42,
            time_ms: 100,
            x: 12.0,
            y: 22.0,
        },
        WaylandDndEvent::Drop { window_id: 42 },
        WaylandDndEvent::Leave { window_id: 42 },
        WaylandDndEvent::SourceTarget {
            mime: Some("text/uri-list".to_owned()),
        },
        WaylandDndEvent::SourceAction {
            action: WL_DND_ACTION_COPY,
        },
        WaylandDndEvent::SourceDropPerformed,
        WaylandDndEvent::SourceFinished,
        WaylandDndEvent::SourceCancelled,
    ];
    assert_eq!(events.len(), 9);
}

#[cfg(target_os = "linux")]
#[test]
fn wayland_incoming_dnd_public_api_exports() {
    use hex_toolkit::{
        GdkDropContext, GdkDropSelectionService, GdkNativeDisplay, GdkWindow, GdkWindowDisplay,
        accept_wayland_drop_enter,
    };

    let _poll_display: fn(&GdkNativeDisplay) -> Vec<WaylandDndEvent> =
        GdkNativeDisplay::poll_wayland_dnd_events;
    let _set_cb_display: fn(
        &GdkNativeDisplay,
        Option<std::sync::Arc<dyn Fn(WaylandDndEvent) + Send + Sync>>,
    ) = GdkNativeDisplay::set_wayland_dnd_event_callback;
    let _disconnect_display: fn(&GdkNativeDisplay, u64) -> bool =
        GdkNativeDisplay::disconnect_wayland_dnd_event;

    let _poll_win_display: fn(&GdkWindowDisplay) -> Vec<WaylandDndEvent> =
        GdkWindowDisplay::poll_wayland_dnd_events;
    let _is_wl_win_display: fn(&GdkWindowDisplay) -> bool = GdkWindowDisplay::is_wayland;
    let _disconnect_win_display: fn(&GdkWindowDisplay, u64) -> bool =
        GdkWindowDisplay::disconnect_wayland_dnd_event;

    let _poll_window: fn(&GdkWindow) -> Vec<WaylandDndEvent> = GdkWindow::poll_wayland_dnd_events;
    let _set_cb_window: fn(
        &GdkWindow,
        Option<std::sync::Arc<dyn Fn(WaylandDndEvent) + Send + Sync>>,
    ) = GdkWindow::set_wayland_dnd_event_callback;
    let _disconnect_window: fn(&GdkWindow, u64) -> bool = GdkWindow::disconnect_wayland_dnd_event;

    let _svc_new: fn(&GdkDropContext) -> Result<GdkDropSelectionService, hex_toolkit::ToolkitError> =
        GdkDropSelectionService::new;
    let _svc_wl: fn(&GdkDropContext) -> Result<GdkDropSelectionService, hex_toolkit::ToolkitError> =
        GdkDropSelectionService::for_wayland;
    let _ctx_is_wl: fn(&GdkDropContext) -> bool = GdkDropContext::is_wayland;
    let _ctx_pos: fn(&GdkDropContext) -> Option<(f64, f64)> = GdkDropContext::wayland_position;
    let _ctx_set_pos: fn(&GdkDropContext, f64, f64) = GdkDropContext::set_wayland_position;
    let _ctx_mime: fn(&GdkDropContext) -> Option<String> = GdkDropContext::wayland_accepted_mime;
    let _ctx_set_mime: fn(&GdkDropContext, Option<&str>) = GdkDropContext::set_wayland_accepted_mime;
    let _accept_enter = accept_wayland_drop_enter;
}

#[test]
fn gdk_drag_offer_convenience_constructors_hide_x11_property_data() {
    use hex_toolkit::GdkDragOffer;

    let raw = GdkDragOffer::from_bytes("application/octet-stream", vec![1, 2, 3, 4])
        .expect("from_bytes");
    assert_eq!(raw.mime(), "application/octet-stream");
    assert_eq!(raw.property_type.as_str(), "application/octet-stream");
    assert_eq!(raw.bytes(), &[1, 2, 3, 4]);

    let typed = GdkDragOffer::from_bytes_typed("text/plain", "UTF8_STRING", b"hello".to_vec())
        .expect("from_bytes_typed");
    assert_eq!(typed.mime(), "text/plain");
    assert_eq!(typed.property_type.as_str(), "UTF8_STRING");
    assert_eq!(typed.bytes(), b"hello");

    let text = GdkDragOffer::from_text("text/plain;charset=utf-8", "HexTk")
        .expect("from_text");
    assert_eq!(text.mime(), "text/plain;charset=utf-8");
    assert_eq!(text.bytes(), b"HexTk");

    let uris = GdkDragOffer::from_uri_list(&["file:///tmp/a.txt", "file:///tmp/b.png"])
        .expect("from_uri_list");
    assert_eq!(uris.mime(), "text/uri-list");
    assert_eq!(uris.bytes(), b"file:///tmp/a.txt\r\nfile:///tmp/b.png\r\n");
}
