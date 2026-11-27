//! Module: hex_toolkit.tests.verify_gdk.g03.drag
//! Purpose: Prove the source-side GdkDragContext and the gdk_drag_* and gdk_drop_* functions with
//! a real XDND peer: drag_begin variants, find-window, motion/status/drop/finished, abort and
//! cancel, the XdndSelection conversion, hotspot and device changes, and the action-changed,
//! cancel, dnd-finished and drop-performed signals with handlers that call back into the context.
//! Created: 2026-11-21
//! Architecture: The source is one FakeSession, the destination a second session (another
//! connection, as another application) whose window is XdndAware. Each side reads its own raw
//! X11 events and forwards the XDND client messages: the source to GdkDragContext::handle_event,
//! the destination to GdkDropContext. Coordinates are root pixels on the 640x480 fake screen.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{SignalLog, shown_toplevel};
use crate::gdk_g03_support::next_raw;
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_desktop::GDK_CURRENT_TIME;
use hex_toolkit::gdk_drag::{
    GdkDragAction, GdkDragActions, GdkDragCancelReason, GdkDragContext, GdkDragError, GdkDragOffer,
    GdkDragPhase, GdkDragProtocol, GdkDropContext, GdkDropPhase, drag_abort, drag_drop,
    drag_drop_done, drag_drop_succeeded, drag_find_window_for_screen, drag_get_selection,
    drag_motion, drag_status, drop_finish, drop_message_type, drop_reply,
};
use hex_toolkit::gdk_values::{GdkAtom, GdkAtomTable};
use hex_toolkit::x11::{X11Atom, X11Event, X11EventKind, X11PeerWindow, X11PropertyData};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const SOURCE_EDGE: i32 = 100;
const DEST_X: i32 = 300;
const DEST_Y: i32 = 50;
const DEST_EDGE: i32 = 200;
/// A root point inside the destination window and one on the bare root.
const OVER_DEST: (i32, i32) = (400, 150);
const OVER_ROOT: (i32, i32) = (200, 400);
const TIME: u32 = 1000;
const PLAIN_TEXT: &[u8] = b"dragged text";

/// Source and destination applications on one fake server.
struct DragScene {
    fake: FakeX,
    source: FakeSession,
    target: FakeSession,
    source_window: GdkWindow,
    dest_window: GdkWindow,
    atoms: GdkAtomTable,
}

impl DragScene {
    fn open() -> Self {
        let fake = FakeX::plain();
        let source = FakeSession::open(&fake);
        let target = FakeSession::open(&fake);
        let source_window = shown_toplevel(&source, 0, 0, SOURCE_EDGE, SOURCE_EDGE);
        let dest_window = shown_toplevel(&target, DEST_X, DEST_Y, DEST_EDGE, DEST_EDGE);
        target.run(dest_window.register_dnd()).unwrap();
        target.run(target.display.sync()).unwrap();
        Self {
            fake,
            source,
            target,
            source_window,
            dest_window,
            atoms: GdkAtomTable::new(),
        }
    }

    fn atom(&mut self, name: &str) -> GdkAtom {
        self.atoms.intern(name, false).unwrap()
    }

    fn pointer(&self) -> hex_toolkit::gdk_device::GdkDevice {
        self.source
            .display
            .get_default_seat()
            .unwrap()
            .get_pointer()
            .unwrap()
    }

    /// A source context with ready text offers that claims XdndSelection.
    fn begin(&mut self, actions: GdkDragActions) -> GdkDragContext {
        let offer = GdkDragOffer {
            target: self.atom("text/plain"),
            property_type: self.atom("text/plain"),
            data: X11PropertyData::from_bytes(PLAIN_TEXT.to_vec()).unwrap(),
        };
        let pointer = self.pointer();
        self.source
            .run(GdkDragContext::begin(
                &self.source_window,
                &pointer,
                vec![offer],
                actions,
                None,
                GDK_CURRENT_TIME,
            ))
            .unwrap()
    }

    /// The destination window as a peer of the source connection, via find-window.
    fn find_dest(&self, context: &GdkDragContext) -> X11PeerWindow {
        let screen = self.source.display.get_default_screen();
        let icon = context.get_drag_window();
        let (found, protocol) = self
            .source
            .run(drag_find_window_for_screen(
                context,
                icon.as_ref(),
                &screen,
                OVER_DEST.0,
                OVER_DEST.1,
            ))
            .unwrap();
        assert_eq!(protocol, GdkDragProtocol::Xdnd);
        found.expect("the XdndAware window is found")
    }

    /// The next XDND client message of the given type at the destination window.
    fn dest_message(&self, name: &str) -> Option<X11Event> {
        let wanted = self.target.atom(name).id();
        let window = self.dest_window.clone();
        next_raw(&self.target, move |event| {
            drop_message_type(&window, event) == Some(wanted)
        })
    }

    /// The next XDND client message of the given type at the source window.
    fn source_message(&self, name: &str) -> Option<X11Event> {
        let wanted = self.source.atom(name).id();
        let window = self.source_window.clone();
        next_raw(&self.source, move |event| {
            drop_message_type(&window, event) == Some(wanted)
        })
    }

    /// Motion over the destination, then the destination admits the XdndEnter and Position.
    fn enter(&self, context: &GdkDragContext, suggested: GdkDragAction) -> GdkDropContext {
        let dest = self.find_dest(context);
        let waiting = self
            .source
            .run(drag_motion(
                context,
                Some(dest),
                GdkDragProtocol::Xdnd,
                OVER_DEST.0,
                OVER_DEST.1,
                Some(suggested),
                context.get_actions(),
                TIME,
            ))
            .unwrap();
        assert!(!waiting, "the first position is sent at once");
        let enter = self.dest_message("XdndEnter").expect("XdndEnter arrives");
        let drop = self
            .target
            .run(GdkDropContext::from_enter(&self.dest_window, &enter))
            .unwrap();
        let position = self
            .dest_message("XdndPosition")
            .expect("XdndPosition arrives");
        drop.observe_event(&position).unwrap();
        drop
    }

    /// Forwards the next source-side XDND reply to the context; true when it was consumed.
    fn deliver(&self, context: &GdkDragContext, name: &str) -> bool {
        let event = self.source_message(name).expect("the reply arrives");
        self.source.run(context.handle_event(&event)).unwrap()
    }

    fn selection_owner(&self, context: &GdkDragContext) -> Option<u32> {
        self.source
            .run(
                self.source
                    .display
                    .selection_owner_get(drag_get_selection(context)),
            )
            .unwrap()
            .window
            .map(X11PeerWindow::id)
    }
}

fn copy_or_move() -> GdkDragActions {
    GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move])
}

/// Records every drag-context signal as text, in emission order.
fn watch(context: &GdkDragContext, log: &SignalLog) {
    let sink = log.clone();
    context.connect_action_changed(move |action| sink.push(format!("action {action:?}")));
    let sink = log.clone();
    context.connect_cancel(move |reason| sink.push(format!("cancel {reason:?}")));
    let sink = log.clone();
    context.connect_dnd_finished(move |success| sink.push(format!("finished {success}")));
    let sink = log.clone();
    context.connect_drop_performed(move |()| sink.push("drop-performed".to_owned()));
}

#[test]
fn drag_begin_starts_at_the_default_pointer_with_an_unmapped_icon() {
    let mut scene = DragScene::open();
    scene.fake.tool_ok("xdotool", &["mousemove", "30", "40"]);
    let targets = vec![scene.atom("text/plain"), scene.atom("STRING")];
    let context = scene
        .source
        .run(GdkDragContext::begin_native(
            &scene.source_window,
            &scene.source.display,
            targets.clone(),
            None,
        ))
        .unwrap();
    assert!(
        context.get_device() == scene.pointer(),
        "the default seat's pointer"
    );
    assert_eq!(context.list_targets(), targets);
    assert_eq!(context.get_protocol(), GdkDragProtocol::None);
    assert_eq!(
        context.get_actions().bits(),
        0,
        "no actions before the first motion"
    );
    assert!(context.get_dest_window().is_none());
    assert_eq!(context.get_selected_action(), None);
    assert_eq!(context.get_suggested_action(), None);
    assert_eq!(context.phase(), GdkDragPhase::Dragging);
    assert!(!drag_drop_succeeded(&context));
    assert_eq!(
        context.get_source_window().native_window(),
        scene.source_window.native_window()
    );
    let icon = context.get_drag_window().expect("an icon window");
    assert!(
        !scene.source.run(icon.is_visible()).unwrap(),
        "the icon starts unmapped"
    );
    // gdk_drag_begin does not take the XdndSelection.
    assert_ne!(
        scene.selection_owner(&context),
        Some(scene.source_window.native_window().id())
    );
    // Two contexts from one window are independent; dropping one retires its own icon.
    let second = scene
        .source
        .run(GdkDragContext::begin_native(
            &scene.source_window,
            &scene.source.display,
            Vec::new(),
            None,
        ))
        .unwrap();
    assert!(!second.same_context(&context));
    let weak = second.downgrade();
    drop(second);
    assert!(weak.upgrade().is_none());
    assert!(!icon.is_destroyed(), "the first context keeps its icon");
    // A display that is not the window's, a closed display and a destroyed window are refused.
    let other = FakeSession::open(&scene.fake);
    assert!(matches!(
        scene.source.run(GdkDragContext::begin_native(
            &scene.source_window,
            &other.display,
            Vec::new(),
            None
        )),
        Err(GdkDragError::DisplayMismatch)
    ));
    other.display.close();
    assert!(
        scene
            .source
            .run(GdkDragContext::begin_native(
                &scene.source_window,
                &other.display,
                Vec::new(),
                None
            ))
            .is_err()
    );
    let gone = scene.source.toplevel(0, 0, 10, 10);
    scene.source.run(gone.destroy()).unwrap();
    assert!(
        scene
            .source
            .run(GdkDragContext::begin_native(
                &gone,
                &scene.source.display,
                Vec::new(),
                None
            ))
            .is_err()
    );
    assert!(context.retire_owned_drag_window());
    assert!(
        !context.retire_owned_drag_window(),
        "the icon is retired once"
    );
}

#[test]
fn drag_begin_from_point_uses_the_given_root_point_and_any_device_of_the_display() {
    let mut scene = DragScene::open();
    let pointer = scene.pointer();
    let target = scene.atom("text/uri-list");
    let context = scene
        .source
        .run(GdkDragContext::begin_native_from_point(
            &scene.source_window,
            &pointer,
            vec![target.clone()],
            None,
            -20,
            i32::from(i16::MAX),
        ))
        .unwrap();
    assert_eq!(context.list_targets(), [target]);
    assert!(context.get_device() == pointer);
    // The icon follows the start point once a hotspot is set: start minus hotspot.
    scene.source.run(context.set_hotspot(5, 7)).unwrap();
    let icon = context.get_drag_window().unwrap();
    let geometry = scene.source.run(icon.get_geometry()).unwrap();
    assert_eq!((geometry.x, geometry.y), (-25.0, f64::from(i16::MAX) - 7.0));
    // A device of another display is refused; so is a destroyed source window.
    let other = FakeSession::open(&scene.fake);
    let foreign = other
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert!(matches!(
        scene.source.run(GdkDragContext::begin_native_from_point(
            &scene.source_window,
            &foreign,
            Vec::new(),
            None,
            0,
            0
        )),
        Err(GdkDragError::DisplayMismatch)
    ));
    let gone = scene.source.toplevel(0, 0, 10, 10);
    scene.source.run(gone.destroy()).unwrap();
    assert!(
        scene
            .source
            .run(GdkDragContext::begin_native_from_point(
                &gone,
                &pointer,
                Vec::new(),
                None,
                0,
                0
            ))
            .is_err()
    );
    scene.source.display.close();
    assert!(
        scene
            .source
            .run(GdkDragContext::begin_native_from_point(
                &scene.source_window,
                &pointer,
                Vec::new(),
                None,
                0,
                0
            ))
            .is_err()
    );
    assert!(
        scene.source.run(context.set_hotspot(0, 0)).is_err(),
        "a closed display ends the drag"
    );
}

#[test]
fn find_window_reports_the_aware_client_the_root_or_nothing() {
    let mut scene = DragScene::open();
    let context = scene.begin(copy_or_move());
    let screen = scene.source.display.get_default_screen();
    let dest = scene.find_dest(&context);
    assert_eq!(dest.id(), scene.dest_window.native_window().id());
    // The bare root speaks the root-window protocol.
    let (root, protocol) = scene
        .source
        .run(drag_find_window_for_screen(
            &context,
            None,
            &screen,
            OVER_ROOT.0,
            OVER_ROOT.1,
        ))
        .unwrap();
    assert_eq!(protocol, GdkDragProtocol::RootWindow);
    assert_eq!(
        root.map(X11PeerWindow::id),
        Some(screen.get_root_window().id())
    );
    // An unaware window is no target; the source window itself is one when it is ignored.
    let (none, protocol) = scene
        .source
        .run(drag_find_window_for_screen(&context, None, &screen, 50, 50))
        .unwrap();
    assert_eq!((none, protocol), (None, GdkDragProtocol::None));
    let (past, _) = scene
        .source
        .run(drag_find_window_for_screen(
            &context,
            Some(&scene.source_window),
            &screen,
            50,
            50,
        ))
        .unwrap();
    assert_eq!(
        past.map(X11PeerWindow::id),
        Some(screen.get_root_window().id()),
        "an ignored window is skipped"
    );
    // Points outside the screen land on the root again; like GDK's dest_xid cache, repeating the
    // last client answers the context's current destination and protocol (none before motion).
    let (outside, protocol) = scene
        .source
        .run(drag_find_window_for_screen(
            &context, None, &screen, -5, 10_000,
        ))
        .unwrap();
    assert_eq!((outside, protocol), (None, GdkDragProtocol::None));
    // A screen of another display is refused; a closed display stops the search.
    let other = FakeSession::open(&scene.fake);
    assert!(matches!(
        scene.source.run(drag_find_window_for_screen(
            &context,
            None,
            &other.display.get_default_screen(),
            0,
            0
        )),
        Err(GdkDragError::DisplayMismatch)
    ));
    scene.source.display.close();
    assert!(
        scene
            .source
            .run(drag_find_window_for_screen(
                &context,
                None,
                &screen,
                OVER_DEST.0,
                OVER_DEST.1
            ))
            .is_err()
    );
}

#[test]
fn a_full_xdnd_drop_emits_action_changed_drop_performed_and_dnd_finished() {
    let mut scene = DragScene::open();
    let context = scene.begin(copy_or_move());
    assert_eq!(
        scene.selection_owner(&context),
        Some(scene.source_window.native_window().id())
    );
    let log = SignalLog::default();
    watch(&context, &log);
    // A reentrant handler reads the context and disconnects itself during its first emission.
    let seen_selected = Rc::new(RefCell::new(Vec::new()));
    let (sink, own) = (seen_selected.clone(), Rc::new(Cell::new(None)));
    let slot = own.clone();
    let weak = context.downgrade();
    let id = context.connect_action_changed(move |action| {
        let context = weak.upgrade().expect("the context is alive");
        sink.borrow_mut()
            .push((*action, context.get_selected_action()));
        if let Some(id) = slot.take() {
            assert!(context.disconnect(id));
        }
    });
    own.set(Some(id));
    let drop = scene.enter(&context, GdkDragAction::Copy);
    assert_eq!(drop.get_suggested_action(), Some(GdkDragAction::Copy));
    assert_eq!(drop.observation().phase, GdkDropPhase::Positioned);
    assert_eq!(
        drop.observation().root_position,
        Some([OVER_DEST.0 as i16, OVER_DEST.1 as i16])
    );
    let names: Vec<String> = drop.list_targets().iter().map(GdkAtom::name).collect();
    assert_eq!(names, ["text/plain"]);
    assert_eq!(context.get_protocol(), GdkDragProtocol::Xdnd);
    assert_eq!(
        context.get_dest_window().map(X11PeerWindow::id),
        Some(scene.dest_window.native_window().id())
    );
    assert_eq!(context.get_suggested_action(), Some(GdkDragAction::Copy));
    assert_eq!(context.get_actions(), copy_or_move());
    assert_eq!(context.get_selected_action(), None, "no status yet");

    // The destination accepts Copy; the status selects it and emits action-changed once.
    scene
        .target
        .run(drag_status(&drop, Some(GdkDragAction::Copy), TIME))
        .unwrap();
    assert!(scene.deliver(&context, "XdndStatus"));
    assert_eq!(context.get_selected_action(), Some(GdkDragAction::Copy));
    assert_eq!(log.take(), ["action Some(Copy)"]);
    assert_eq!(
        *seen_selected.borrow(),
        [(Some(GdkDragAction::Copy), Some(GdkDragAction::Copy))]
    );
    // The same status again changes nothing and emits nothing.
    scene
        .source
        .run(drag_motion(
            &context,
            context.get_dest_window(),
            GdkDragProtocol::Xdnd,
            OVER_DEST.0 + 1,
            OVER_DEST.1,
            Some(GdkDragAction::Copy),
            copy_or_move(),
            TIME + 1,
        ))
        .unwrap();
    let position = scene
        .dest_message("XdndPosition")
        .expect("a second position");
    drop.observe_event(&position).unwrap();
    scene
        .target
        .run(drag_status(&drop, Some(GdkDragAction::Copy), TIME + 1))
        .unwrap();
    assert!(scene.deliver(&context, "XdndStatus"));
    assert!(
        log.take().is_empty(),
        "no action-changed for an unchanged action"
    );
    assert_eq!(
        seen_selected.borrow().len(),
        1,
        "the disconnected handler stays quiet"
    );

    // gdk_drag_drop sends XdndDrop and emits drop-performed before the reply.
    let dropped_log = log.clone();
    let phase_seen = Rc::new(Cell::new(None));
    let phase_sink = phase_seen.clone();
    let weak = context.downgrade();
    context.connect_drop_performed(move |()| {
        phase_sink.set(weak.upgrade().map(|context| context.phase()));
        dropped_log.push("drop-performed handler".to_owned());
    });
    scene.source.run(drag_drop(&context, TIME + 2)).unwrap();
    assert_eq!(log.take(), ["drop-performed", "drop-performed handler"]);
    assert_eq!(phase_seen.get(), Some(GdkDragPhase::DropSent));
    assert_eq!(context.phase(), GdkDragPhase::DropSent);
    assert!(!drag_drop_succeeded(&context), "not before XdndFinished");
    let drop_event = scene.dest_message("XdndDrop").expect("XdndDrop arrives");
    let observed = drop.observe_event(&drop_event).unwrap().unwrap();
    assert_eq!(
        (observed.phase, observed.time),
        (GdkDropPhase::Dropped, TIME + 2)
    );
    // The destination finishes successfully: dnd-finished(true), the selection is released.
    let finished_log = log.clone();
    let weak = context.downgrade();
    context.connect_dnd_finished(move |_| {
        let context = weak.upgrade().unwrap();
        finished_log.push(format!(
            "finished handler succeeded={}",
            drag_drop_succeeded(&context)
        ));
    });
    scene
        .target
        .run(drop_finish(&drop, true, TIME + 3))
        .unwrap();
    assert!(scene.deliver(&context, "XdndFinished"));
    assert_eq!(
        log.take(),
        ["finished true", "finished handler succeeded=true"]
    );
    assert_eq!(context.phase(), GdkDragPhase::Finished);
    assert!(drag_drop_succeeded(&context));
    assert_ne!(
        scene.selection_owner(&context),
        Some(scene.source_window.native_window().id())
    );
    // A finished drag takes no more motion, drop, abort or hotspot.
    assert!(scene.source.run(drag_drop(&context, TIME + 4)).is_err());
    assert!(
        scene
            .source
            .run(context.abort(GdkDragCancelReason::User, TIME + 4))
            .is_err()
    );
    assert!(scene.source.run(context.set_hotspot(1, 1)).is_err());
    assert!(context.set_device(&scene.pointer()).is_err());
    assert!(log.take().is_empty());
    assert_eq!(drop.observation().phase, GdkDropPhase::Finished);
}

#[test]
fn a_failed_finish_and_drop_done_report_failure_and_hide_on_success() {
    let mut scene = DragScene::open();
    let context = scene.begin(copy_or_move());
    let log = SignalLog::default();
    watch(&context, &log);
    let drop = scene.enter(&context, GdkDragAction::Move);
    scene
        .target
        .run(drag_status(&drop, Some(GdkDragAction::Move), TIME))
        .unwrap();
    assert!(scene.deliver(&context, "XdndStatus"));
    scene.source.run(drag_drop(&context, TIME)).unwrap();
    let event = scene.dest_message("XdndDrop").unwrap();
    drop.observe_event(&event).unwrap();
    scene.target.run(drop_finish(&drop, false, TIME)).unwrap();
    assert!(scene.deliver(&context, "XdndFinished"));
    assert_eq!(
        log.take(),
        ["action Some(Move)", "drop-performed", "finished false"]
    );
    assert!(!drag_drop_succeeded(&context));
    assert_eq!(context.drop_succeeded(), Some(false));
    assert!(
        scene.target.run(drop_finish(&drop, true, TIME)).is_err(),
        "a drop finishes once"
    );

    // drop_done on a fresh, shown icon: success hides it; repeating changes nothing.
    let done = scene.begin(copy_or_move());
    scene
        .source
        .run(drag_motion(
            &done,
            None,
            GdkDragProtocol::None,
            20,
            20,
            Some(GdkDragAction::Copy),
            copy_or_move(),
            TIME,
        ))
        .unwrap();
    let icon = done.get_drag_window().unwrap();
    scene.source.run(icon.show()).unwrap();
    assert!(scene.source.run(icon.is_visible()).unwrap());
    scene.source.run(drag_drop_done(&done, true));
    assert!(
        !scene.source.run(icon.is_visible()).unwrap(),
        "a successful drop hides the icon"
    );
    scene.source.run(icon.show()).unwrap();
    scene.source.run(drag_drop_done(&done, true));
    assert!(
        scene.source.run(icon.is_visible()).unwrap(),
        "only the first drop_done acts"
    );
    // A failure without a bound event runtime cannot animate: the icon simply stays.
    let failed = scene.begin(copy_or_move());
    let failed_icon = failed.get_drag_window().unwrap();
    scene.source.run(failed_icon.show()).unwrap();
    scene.source.run(drag_drop_done(&failed, false));
    assert!(scene.source.run(failed_icon.is_visible()).unwrap());
    assert!(!failed.cancel_drop_animation(), "no animation was started");
    // After the display closes drop_done returns quietly and the context stays readable.
    let late = scene.begin(copy_or_move());
    scene.source.display.close();
    scene.source.run(drag_drop_done(&late, true));
    assert_eq!(late.phase(), GdkDragPhase::Dragging);
}

#[test]
fn drag_abort_leaves_the_destination_without_cancel_and_drop_reply_does_nothing() {
    let mut scene = DragScene::open();
    let context = scene.begin(copy_or_move());
    let log = SignalLog::default();
    watch(&context, &log);
    // Without a destination abort sends nothing and succeeds.
    scene.source.run(drag_abort(&context, TIME)).unwrap();
    let drop = scene.enter(&context, GdkDragAction::Copy);
    drop_reply(&context, true, TIME);
    drop_reply(&context, false, TIME);
    assert_eq!(
        context.phase(),
        GdkDragPhase::Dragging,
        "drop_reply changes nothing"
    );
    assert_eq!(context.get_selected_action(), None);
    scene.source.run(drag_abort(&context, TIME)).unwrap();
    let leave = scene.dest_message("XdndLeave").expect("XdndLeave arrives");
    assert_eq!(
        drop.observe_event(&leave).unwrap().map(|seen| seen.phase),
        Some(GdkDropPhase::Left)
    );
    assert!(context.get_dest_window().is_none());
    assert_eq!(
        context.phase(),
        GdkDragPhase::Dragging,
        "abort is not a cancel"
    );
    assert!(log.take().is_empty(), "no cancel and no finished signal");
    // A left drop takes no status and no finish.
    assert!(
        scene
            .target
            .run(drag_status(&drop, Some(GdkDragAction::Copy), TIME))
            .is_err()
    );
    assert!(scene.target.run(drop_finish(&drop, true, TIME)).is_err());
    // As GDK keeps its dest_xid, finding the same client again answers the context's current
    // (left) destination with the old protocol; another client first makes it fresh.
    let screen = scene.source.display.get_default_screen();
    let cached = scene
        .source
        .run(drag_find_window_for_screen(
            &context,
            None,
            &screen,
            OVER_DEST.0,
            OVER_DEST.1,
        ))
        .unwrap();
    assert_eq!(cached, (None, GdkDragProtocol::Xdnd));
    scene
        .source
        .run(drag_find_window_for_screen(
            &context,
            None,
            &screen,
            OVER_ROOT.0,
            OVER_ROOT.1,
        ))
        .unwrap();
    let again = scene.enter(&context, GdkDragAction::Move);
    assert_eq!(again.get_suggested_action(), Some(GdkDragAction::Move));
    assert_eq!(log.take(), Vec::<String>::new());
    scene.source.display.close();
    assert!(scene.source.run(drag_abort(&context, TIME)).is_err());
}

#[test]
fn cancel_is_emitted_for_user_abort_and_for_a_lost_selection() {
    let mut scene = DragScene::open();
    let context = scene.begin(copy_or_move());
    let log = SignalLog::default();
    watch(&context, &log);
    // A cancel handler calling abort again is refused, not re-entered.
    let nested = Rc::new(RefCell::new(Vec::new()));
    let (sink, weak, session_context) = (
        nested.clone(),
        context.downgrade(),
        scene.source.context.clone(),
    );
    context.connect_cancel(move |_| {
        let context = weak.upgrade().unwrap();
        let again = session_context.wait_future(
            context.abort(GdkDragCancelReason::Error, TIME),
            Duration::from_secs(5),
        );
        sink.borrow_mut().push(matches!(again, Ok(Err(_)) | Err(_)));
    });
    let drop = scene.enter(&context, GdkDragAction::Copy);
    scene
        .source
        .run(context.abort(GdkDragCancelReason::User, GDK_CURRENT_TIME))
        .unwrap();
    assert_eq!(log.take(), ["cancel User"]);
    assert_eq!(*nested.borrow(), [true]);
    assert_eq!(context.phase(), GdkDragPhase::Cancelled);
    assert_eq!(context.drop_succeeded(), Some(false));
    let leave = scene
        .dest_message("XdndLeave")
        .expect("the destination is left");
    assert_eq!(
        drop.observe_event(&leave).unwrap().map(|seen| seen.phase),
        Some(GdkDropPhase::Left)
    );
    assert_ne!(
        scene.selection_owner(&context),
        Some(scene.source_window.native_window().id())
    );
    assert!(
        scene
            .source
            .run(context.abort(GdkDragCancelReason::User, TIME))
            .is_err()
    );
    assert_eq!(log.take(), Vec::<String>::new(), "cancel is emitted once");

    // Another client taking XdndSelection cancels the drag with SelectionLost.
    let lost = scene.begin(copy_or_move());
    let lost_log = SignalLog::default();
    watch(&lost, &lost_log);
    let thief = scene.target.toplevel(0, 0, 5, 5);
    let selection = scene.target.atom("XdndSelection");
    scene
        .target
        .run(scene.target.display.selection_owner_set(
            selection,
            Some(thief.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    let source_window = scene.source_window.native_window().id();
    let cleared = next_raw(&scene.source, move |event| {
        matches!(event.kind, X11EventKind::SelectionCleared { owner_window, .. } if owner_window == source_window)
    })
    .expect("SelectionClear arrives");
    assert!(scene.source.run(lost.handle_event(&cleared)).unwrap());
    assert_eq!(lost_log.take(), ["cancel SelectionLost"]);
    assert_eq!(lost.phase(), GdkDragPhase::Cancelled);
    assert!(
        !scene.source.run(lost.handle_event(&cleared)).unwrap(),
        "a second clear is ignored"
    );
}

#[test]
fn the_drag_selection_answers_targets_and_offers_through_xdnd_selection() {
    let mut scene = DragScene::open();
    let context = scene.begin(copy_or_move());
    let selection: X11Atom = drag_get_selection(&context);
    assert_eq!(selection.id(), scene.source.atom("XdndSelection").id());
    assert_eq!(drag_get_selection(&context), context.get_selection());
    let requestor = scene.target.toplevel(0, 0, 5, 5);
    let (wanted, text) = (
        scene.target.atom("XdndSelection"),
        scene.target.atom("text/plain"),
    );
    let convert = |target: X11Atom| -> Option<Vec<u8>> {
        scene
            .target
            .run(scene.target.display.selection_convert(
                requestor.native_window(),
                wanted,
                target,
                GDK_CURRENT_TIME,
            ))
            .unwrap();
        scene.target.run(scene.target.display.sync()).unwrap();
        let request = next_raw(&scene.source, |event| {
            matches!(event.kind, X11EventKind::SelectionRequested(_))
        })
        .expect("the source receives the request");
        assert!(scene.source.run(context.handle_event(&request)).unwrap());
        let notified = next_raw(&scene.target, |event| {
            matches!(event.kind, X11EventKind::SelectionNotified(_))
        })
        .expect("the requestor is notified");
        let X11EventKind::SelectionNotified(notice) = notified.kind else {
            unreachable!()
        };
        notice.property?;
        let reply = scene
            .target
            .run(
                scene
                    .target
                    .display
                    .selection_property_get(requestor.native_window()),
            )
            .unwrap();
        reply.data.map(|data| data.encoded().to_vec())
    };
    assert_eq!(convert(text).as_deref(), Some(PLAIN_TEXT));
    let targets = convert(scene.target.atom("TARGETS")).expect("TARGETS is answered");
    let ids: Vec<u32> = targets
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect();
    assert_eq!(
        ids,
        [
            text.id(),
            scene.target.atom("TARGETS").id(),
            scene.target.atom("TIMESTAMP").id()
        ]
    );
    assert_eq!(
        convert(scene.target.atom("image/png")),
        None,
        "an unknown target is refused"
    );
    // A request for another selection or after the drag ended is not this context's.
    context.drop_reply(true, TIME);
    scene
        .source
        .run(context.abort(GdkDragCancelReason::User, GDK_CURRENT_TIME))
        .unwrap();
    scene
        .target
        .run(scene.target.display.selection_convert(
            requestor.native_window(),
            wanted,
            text,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    scene.target.run(scene.target.display.sync()).unwrap();
    let refused = next_raw(&scene.target, |event| {
        matches!(event.kind, X11EventKind::SelectionNotified(_))
    })
    .expect("the server answers the unowned selection");
    assert!(
        matches!(refused.kind, X11EventKind::SelectionNotified(notice) if notice.property.is_none())
    );
}

#[test]
fn hotspot_and_device_changes_check_the_drag_and_its_display() {
    let mut scene = DragScene::open();
    let context = scene.begin(copy_or_move());
    let pointer = scene.pointer();
    let keyboard = scene
        .source
        .display
        .get_default_seat()
        .unwrap()
        .get_keyboard()
        .unwrap();
    context.set_device(&keyboard).unwrap();
    assert!(context.get_device() == keyboard);
    let other = FakeSession::open(&scene.fake);
    let foreign = other
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert!(matches!(
        context.set_device(&foreign),
        Err(GdkDragError::DisplayMismatch)
    ));
    assert!(
        context.get_device() == keyboard,
        "a refused device changes nothing"
    );
    context.set_device(&pointer).unwrap();
    // Motion places the icon at the pointer minus the hotspot, extreme hotspots included.
    scene
        .source
        .run(drag_motion(
            &context,
            None,
            GdkDragProtocol::None,
            120,
            130,
            Some(GdkDragAction::Copy),
            copy_or_move(),
            TIME,
        ))
        .unwrap();
    let icon = context.get_drag_window().unwrap();
    for (hotspot, expected) in [
        ((10, 20), (110.0, 110.0)),
        ((-5, -6), (125.0, 136.0)),
        ((0, 0), (120.0, 130.0)),
    ] {
        scene
            .source
            .run(context.set_hotspot(hotspot.0, hotspot.1))
            .unwrap();
        let geometry = scene.source.run(icon.get_geometry()).unwrap();
        assert_eq!((geometry.x, geometry.y), expected, "hotspot {hotspot:?}");
    }
    // A hotspot that moves the icon outside the 16-bit root range is refused, not wrapped.
    assert!(matches!(
        scene.source.run(context.set_hotspot(i16::MIN, i16::MAX)),
        Err(GdkDragError::Window(_))
    ));
    let geometry = scene.source.run(icon.get_geometry()).unwrap();
    assert_eq!(
        (geometry.x, geometry.y),
        (120.0, 130.0),
        "the icon did not move"
    );
    // Without a destination drag_motion reports nothing pending and drop is refused.
    assert!(matches!(
        scene.source.run(drag_drop(&context, TIME)),
        Err(GdkDragError::UnsupportedProtocol(GdkDragProtocol::None))
    ));
    // A protocol that does not match the window is refused instead of GDK's warning.
    let dest = scene.find_dest(&context);
    assert!(matches!(
        scene.source.run(drag_motion(
            &context,
            Some(dest),
            GdkDragProtocol::RootWindow,
            1,
            1,
            None,
            copy_or_move(),
            TIME
        )),
        Err(GdkDragError::UnsupportedProtocol(
            GdkDragProtocol::RootWindow
        ))
    ));
    // Cancelled: device and hotspot are refused.
    scene
        .source
        .run(context.abort(GdkDragCancelReason::User, GDK_CURRENT_TIME))
        .unwrap();
    assert!(context.set_device(&pointer).is_err());
    assert!(scene.source.run(context.set_hotspot(1, 1)).is_err());
}
