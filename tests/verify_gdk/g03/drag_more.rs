//! Module: hex_toolkit.tests.verify_gdk.g03.drag_more
//! Purpose: Prove further drag rules of GTK 3.24.52's X11 backend: owned begin with its XDND
//! properties and refusals, pending drag_motion, XdndProxy and v4 peers, XdndFinished success,
//! the root-window protocol, stolen XdndSelection, destination refusals and late context state.
//! Created: 2026-11-21
//! Architecture: As g03/drag.rs, a source FakeSession and a destination session share one Xvfb;
//! peers that GTK windows would be (an XDND v4 client, a proxy owner) are plain windows of the
//! destination connection whose XdndAware and XdndProxy properties the test writes itself, and
//! raw client messages are sent through that connection's worker.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{SignalLog, shown_toplevel};
use crate::gdk_g03_support::next_raw;
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_desktop::GDK_CURRENT_TIME;
use hex_toolkit::gdk_drag::{
    GdkDragAction, GdkDragActions, GdkDragCancelReason, GdkDragContext, GdkDragError, GdkDragOffer,
    GdkDragPhase, GdkDragProtocol, GdkDropContext, GdkDropPhase, drag_drop, drag_drop_succeeded,
    drag_find_window_for_screen, drag_motion, drag_status, drop_finish, drop_message_type,
};
use hex_toolkit::gdk_values::{GdkAtom, GdkAtomTable};
use hex_toolkit::x11::{
    X11DesktopOperation, X11Event, X11EventKind, X11PeerWindow, X11PropertyData, X11PropertyMode,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult};

const TIME: u32 = 2000;
const XDND_V4: u32 = 4;
const OFFER_TEXT: &[u8] = b"offered";
const DEST: (i32, i32, i32) = (300, 50, 200);
const OVER_DEST: (i32, i32) = (400, 150);

struct Peers {
    fake: FakeX,
    source: FakeSession,
    target: FakeSession,
    source_window: GdkWindow,
    atoms: GdkAtomTable,
}

impl Peers {
    fn open() -> Self {
        let fake = FakeX::plain();
        let source = FakeSession::open(&fake);
        let target = FakeSession::open(&fake);
        let source_window = shown_toplevel(&source, 0, 0, 100, 100);
        Self {
            fake,
            source,
            target,
            source_window,
            atoms: GdkAtomTable::new(),
        }
    }

    fn atom(&mut self, name: &str) -> GdkAtom {
        self.atoms.intern(name, false).unwrap()
    }

    fn offer(&mut self, name: &str) -> GdkDragOffer {
        GdkDragOffer {
            target: self.atom(name),
            property_type: self.atom("STRING"),
            data: X11PropertyData::from_bytes(OFFER_TEXT.to_vec()).unwrap(),
        }
    }

    fn pointer(&self) -> hex_toolkit::gdk_device::GdkDevice {
        self.source
            .display
            .get_default_seat()
            .unwrap()
            .get_pointer()
            .unwrap()
    }

    fn begin(&mut self, offers: Vec<GdkDragOffer>) -> GdkDragContext {
        let actions = GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move]);
        let pointer = self.pointer();
        self.source
            .run(GdkDragContext::begin(
                &self.source_window,
                &pointer,
                offers,
                actions,
                None,
                GDK_CURRENT_TIME,
            ))
            .unwrap()
    }

    /// A shown destination-side window at the usual place, optionally XdndAware at a version.
    fn dest_window(&self, aware: Option<u32>) -> GdkWindow {
        let window = shown_toplevel(&self.target, DEST.0, DEST.1, DEST.2, DEST.2);
        if let Some(version) = aware {
            self.set_words(&window, "XdndAware", "ATOM", vec![version]);
        }
        window
    }

    fn set_words(&self, window: &GdkWindow, name: &str, kind: &str, words: Vec<u32>) {
        self.target
            .run(self.target.display.property_change(
                window.native_window(),
                self.target.atom(name),
                self.target.atom(kind),
                X11PropertyMode::Replace,
                X11PropertyData::from_words(words).unwrap(),
            ))
            .unwrap();
        self.target.run(self.target.display.sync()).unwrap();
    }

    fn find(&self, context: &GdkDragContext) -> (Option<X11PeerWindow>, GdkDragProtocol) {
        let screen = self.source.display.get_default_screen();
        self.source
            .run(drag_find_window_for_screen(
                context,
                None,
                &screen,
                OVER_DEST.0,
                OVER_DEST.1,
            ))
            .unwrap()
    }

    fn message_at(&self, window: &GdkWindow, name: &str) -> Option<X11Event> {
        let wanted = self.target.atom(name).id();
        let window = window.clone();
        next_raw(&self.target, move |event| {
            drop_message_type(&window, event) == Some(wanted)
        })
    }

    fn reply(&self, context: &GdkDragContext, name: &str) -> bool {
        let wanted = self.source.atom(name).id();
        let window = self.source_window.clone();
        let event = next_raw(&self.source, move |event| {
            drop_message_type(&window, event) == Some(wanted)
        })
        .expect("the reply arrives");
        self.source.run(context.handle_event(&event)).unwrap()
    }

    /// Sends a raw XDND client message from the destination connection to the source window.
    fn send_raw(&self, from: &GdkWindow, name: &str, words: [u32; 4]) {
        let source = self.target_peer(self.source_window.native_window().id());
        let payload = [
            from.native_window().id(),
            words[0],
            words[1],
            words[2],
            words[3],
        ];
        let operation = X11Operation::Desktop(X11DesktopOperation::ClientMessage {
            destination: source,
            window: source,
            message_type: self.target.atom(name),
            payload,
        });
        let pending = self.target.display.worker().submit(operation).unwrap();
        assert!(self.target.run(pending).is_ok());
        self.target.run(self.target.display.sync()).unwrap();
    }

    fn target_peer(&self, id: u32) -> X11PeerWindow {
        let pending = self
            .target
            .display
            .worker()
            .submit(X11Operation::Desktop(X11DesktopOperation::PeerWindow {
                id,
            }))
            .unwrap();
        match self.target.run(pending) {
            Ok(X11OperationResult::Desktop(hex_toolkit::x11::X11DesktopResult::PeerWindow(
                peer,
            ))) => peer,
            other => panic!("peer {other:?}"),
        }
    }
}

fn words(data: &[u8]) -> Vec<u32> {
    data.chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect()
}

#[test]
fn an_owned_begin_publishes_targets_and_actions_and_refuses_bad_offers() {
    let mut peers = Peers::open();
    let offers = vec![
        peers.offer("text/plain"),
        peers.offer("STRING"),
        peers.offer("TEXT"),
        peers.offer("UTF8_STRING"),
    ];
    let context = peers.begin(offers);
    let names: Vec<String> = context.list_targets().iter().map(GdkAtom::name).collect();
    assert_eq!(names, ["text/plain", "STRING", "TEXT", "UTF8_STRING"]);
    assert_eq!(
        context.get_actions(),
        GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move])
    );
    // XdndTypeList and XdndActionList are on the source window for any client to read.
    let window = peers.target_peer(peers.source_window.native_window().id());
    let read = |name: &str| {
        peers
            .target
            .run(peers.target.display.property_get(
                window,
                peers.target.atom(name),
                None,
                0,
                64,
                false,
            ))
            .unwrap()
            .data
            .map(|data| words(data.encoded()))
            .unwrap_or_default()
    };
    let expected: Vec<u32> = ["text/plain", "STRING", "TEXT", "UTF8_STRING"]
        .iter()
        .map(|name| peers.target.atom(name).id())
        .collect();
    assert_eq!(read("XdndTypeList"), expected);
    assert_eq!(
        read("XdndActionList"),
        [
            peers.target.atom("XdndActionCopy").id(),
            peers.target.atom("XdndActionMove").id()
        ]
    );
    // The owned begin takes XdndSelection for the source window.
    let owner = peers
        .source
        .run(
            peers
                .source
                .display
                .selection_owner_get(context.get_selection()),
        )
        .unwrap();
    assert_eq!(
        owner.window.map(X11PeerWindow::id),
        Some(peers.source_window.native_window().id())
    );
    // Refusals: no offers, no actions, duplicate targets, an icon of another display.
    let pointer = peers.pointer();
    let copy = GdkDragActions::new([GdkDragAction::Copy]);
    let one = peers.offer("text/plain");
    assert!(matches!(
        peers.source.run(GdkDragContext::begin(
            &peers.source_window,
            &pointer,
            Vec::new(),
            copy,
            None,
            GDK_CURRENT_TIME
        )),
        Err(GdkDragError::InvalidOffer)
    ));
    assert!(matches!(
        peers.source.run(GdkDragContext::begin(
            &peers.source_window,
            &pointer,
            vec![one.clone()],
            GdkDragActions::new([]),
            None,
            GDK_CURRENT_TIME
        )),
        Err(GdkDragError::InvalidOffer)
    ));
    assert!(matches!(
        peers.source.run(GdkDragContext::begin(
            &peers.source_window,
            &pointer,
            vec![one.clone(), one.clone()],
            copy,
            None,
            GDK_CURRENT_TIME
        )),
        Err(GdkDragError::InvalidOffer)
    ));
    let foreign_icon = peers.target.toplevel(0, 0, 5, 5);
    assert!(matches!(
        peers.source.run(GdkDragContext::begin(
            &peers.source_window,
            &pointer,
            vec![one],
            copy,
            Some(&foreign_icon),
            GDK_CURRENT_TIME
        )),
        Err(GdkDragError::DisplayMismatch)
    ));
    // A caller's icon is used as the drag window but not owned: it is never retired.
    let own_icon = peers.source.toplevel(0, 0, 8, 8);
    let offer = peers.offer("text/plain");
    let with_icon = peers
        .source
        .run(GdkDragContext::begin(
            &peers.source_window,
            &pointer,
            vec![offer],
            copy,
            Some(&own_icon),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    assert_eq!(
        with_icon
            .get_drag_window()
            .map(|icon| icon.native_window().id()),
        Some(own_icon.native_window().id())
    );
    assert!(!with_icon.retire_owned_drag_window());
    drop(with_icon);
    assert!(!own_icon.is_destroyed(), "the caller keeps its icon");
    // A destroyed source window is still the context's source; motion on it fails.
    let doomed = peers.source.toplevel(0, 0, 8, 8);
    let offer = peers.offer("text/plain");
    let orphan = peers
        .source
        .run(GdkDragContext::begin(
            &doomed,
            &pointer,
            vec![offer],
            copy,
            None,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    peers.source.run(doomed.destroy()).unwrap();
    assert_eq!(
        orphan.get_source_window().native_window(),
        doomed.native_window()
    );
    assert!(orphan.get_source_window().is_destroyed());
    assert!(
        peers
            .source
            .run(drag_motion(
                &orphan,
                None,
                GdkDragProtocol::None,
                1,
                1,
                Some(GdkDragAction::Copy),
                copy,
                TIME
            ))
            .is_err()
    );
}

#[test]
fn drag_motion_waits_for_status_and_resends_the_latest_position() {
    let mut peers = Peers::open();
    let text = peers.offer("text/plain");
    let context = peers.begin(vec![text]);
    let dest = peers.dest_window(Some(5));
    let (found, protocol) = peers.find(&context);
    let found = found.expect("an aware window");
    let possible = context.get_actions();
    let motion = |x: i32, time: u32| {
        peers
            .source
            .run(drag_motion(
                &context,
                Some(found),
                protocol,
                x,
                OVER_DEST.1,
                Some(GdkDragAction::Move),
                possible,
                time,
            ))
            .unwrap()
    };
    assert!(
        !motion(OVER_DEST.0, TIME),
        "the first position goes out at once"
    );
    assert!(
        motion(OVER_DEST.0 + 5, TIME + 1),
        "a second motion waits for the status"
    );
    assert!(motion(OVER_DEST.0 + 9, TIME + 2));
    let enter = peers.message_at(&dest, "XdndEnter").expect("XdndEnter");
    let drop = peers
        .target
        .run(GdkDropContext::from_enter(&dest, &enter))
        .unwrap();
    assert_eq!(drop.version(), 5);
    let first = peers.message_at(&dest, "XdndPosition").unwrap();
    assert_eq!(
        drop.observe_event(&first).unwrap().unwrap().root_position,
        Some([OVER_DEST.0 as i16, OVER_DEST.1 as i16])
    );
    assert_eq!(drop.get_suggested_action(), Some(GdkDragAction::Move));
    peers
        .target
        .run(drag_status(&drop, Some(GdkDragAction::Move), TIME))
        .unwrap();
    assert!(peers.reply(&context, "XdndStatus"));
    // The status releases the newest waiting position (the middle one is skipped).
    let latest = peers
        .message_at(&dest, "XdndPosition")
        .expect("the waiting position");
    let observed = drop.observe_event(&latest).unwrap().unwrap();
    assert_eq!(
        observed.root_position,
        Some([(OVER_DEST.0 + 9) as i16, OVER_DEST.1 as i16])
    );
    assert_eq!(observed.time, TIME + 2);
    assert_eq!(context.get_selected_action(), Some(GdkDragAction::Move));
}

#[test]
fn an_xdnd_proxy_receives_the_messages_for_its_window() {
    let mut peers = Peers::open();
    let text = peers.offer("text/plain");
    let context = peers.begin(vec![text]);
    let client = peers.dest_window(None);
    let proxy = peers.target.toplevel(0, 0, 1, 1);
    peers.set_words(&proxy, "XdndAware", "ATOM", vec![5]);
    peers.set_words(
        &proxy,
        "XdndProxy",
        "WINDOW",
        vec![proxy.native_window().id()],
    );
    peers.set_words(
        &client,
        "XdndProxy",
        "WINDOW",
        vec![proxy.native_window().id()],
    );
    let (found, protocol) = peers.find(&context);
    assert_eq!(protocol, GdkDragProtocol::Xdnd);
    assert_eq!(
        found.map(X11PeerWindow::id),
        Some(client.native_window().id()),
        "find reports the client, not the proxy"
    );
    peers
        .source
        .run(drag_motion(
            &context,
            found,
            protocol,
            OVER_DEST.0,
            OVER_DEST.1,
            Some(GdkDragAction::Copy),
            context.get_actions(),
            TIME,
        ))
        .unwrap();
    assert_eq!(
        context.get_dest_window().map(X11PeerWindow::id),
        Some(client.native_window().id())
    );
    // The proxy window receives the XdndEnter, addressed to the client window.
    let enter_atom = peers.target.atom("XdndEnter").id();
    let at_proxy = next_raw(&peers.target, |event| {
        matches!(event.kind, X11EventKind::ClientMessage { message_type, .. } if message_type == enter_atom)
    })
    .expect("the proxy gets XdndEnter");
    let X11EventKind::ClientMessage { window, .. } = at_proxy.kind else {
        unreachable!()
    };
    assert_eq!(
        window,
        client.native_window().id(),
        "the message names the client window"
    );
}

#[test]
fn finished_success_follows_gtks_xdnd_version_rules() {
    let mut peers = Peers::open();
    // An XDND v4 peer: success is the accepted action, whatever the finished flags say.
    let offer = peers.offer("text/plain");
    let context = peers.begin(vec![offer]);
    let dest = peers.dest_window(Some(XDND_V4));
    let (found, protocol) = peers.find(&context);
    peers
        .source
        .run(drag_motion(
            &context,
            found,
            protocol,
            OVER_DEST.0,
            OVER_DEST.1,
            Some(GdkDragAction::Copy),
            context.get_actions(),
            TIME,
        ))
        .unwrap();
    let enter = peers.message_at(&dest, "XdndEnter").expect("XdndEnter");
    let X11EventKind::ClientMessage { data, .. } = enter.kind else {
        unreachable!()
    };
    assert_eq!(
        u32::from_le_bytes(data[4..8].try_into().unwrap()) >> 24,
        XDND_V4,
        "the source speaks v4"
    );
    let copy_atom = peers.target.atom("XdndActionCopy").id();
    peers.send_raw(&dest, "XdndStatus", [1, 0, 0, copy_atom]);
    assert!(peers.reply(&context, "XdndStatus"));
    assert_eq!(context.get_selected_action(), Some(GdkDragAction::Copy));
    peers.source.run(drag_drop(&context, TIME)).unwrap();
    peers.send_raw(&dest, "XdndFinished", [0, 0, 0, 0]);
    let log = SignalLog::default();
    let sink = log.clone();
    context.connect_dnd_finished(move |success| sink.push(format!("finished {success}")));
    assert!(peers.reply(&context, "XdndFinished"));
    assert_eq!(log.take(), ["finished true"]);
    assert!(drag_drop_succeeded(&context), "v4 has no failure flag");

    // A v5 peer: the finished flag alone decides, as in gdkdnd-x11.c (drop_failed = !l[1]).
    let offer = peers.offer("text/plain");
    let second = peers.begin(vec![offer]);
    let dest5 = peers.dest_window(Some(5));
    let (found, protocol) = {
        let screen = peers.source.display.get_default_screen();
        peers
            .source
            .run(drag_find_window_for_screen(
                &second,
                None,
                &screen,
                OVER_DEST.0,
                OVER_DEST.1,
            ))
            .unwrap()
    };
    peers
        .source
        .run(drag_motion(
            &second,
            found,
            protocol,
            OVER_DEST.0,
            OVER_DEST.1,
            Some(GdkDragAction::Copy),
            second.get_actions(),
            TIME,
        ))
        .unwrap();
    assert!(peers.message_at(&dest5, "XdndEnter").is_some());
    peers.send_raw(&dest5, "XdndStatus", [1, 0, 0, copy_atom]);
    assert!(peers.reply(&second, "XdndStatus"));
    peers.source.run(drag_drop(&second, TIME)).unwrap();
    peers.send_raw(&dest5, "XdndFinished", [1, 0, 0, 0]);
    assert!(peers.reply(&second, "XdndFinished"));
    assert!(
        drag_drop_succeeded(&second),
        "accepted with no action atom is still a success"
    );
    // A finished message from the wrong window or before the drop is not this drag's.
    let offer = peers.offer("text/plain");
    let third = peers.begin(vec![offer]);
    peers.send_raw(&dest5, "XdndFinished", [1, 0, 0, 0]);
    assert!(!peers.reply(&third, "XdndFinished"));
    assert_eq!(third.phase(), GdkDragPhase::Dragging);
}

#[test]
fn the_root_window_protocol_accepts_only_root_drop_targets() {
    let mut peers = Peers::open();
    let screen = peers.source.display.get_default_screen();
    let plain = peers.offer("text/plain");
    let context = peers.begin(vec![plain]);
    let log = SignalLog::default();
    let sink = log.clone();
    context.connect_action_changed(move |action| sink.push(format!("action {action:?}")));
    let (root, protocol) = peers
        .source
        .run(drag_find_window_for_screen(
            &context, None, &screen, 200, 400,
        ))
        .unwrap();
    assert_eq!(protocol, GdkDragProtocol::RootWindow);
    let waiting = peers
        .source
        .run(drag_motion(
            &context,
            root,
            protocol,
            200,
            400,
            Some(GdkDragAction::Copy),
            context.get_actions(),
            TIME,
        ))
        .unwrap();
    assert!(!waiting);
    assert_eq!(context.get_protocol(), GdkDragProtocol::RootWindow);
    assert_eq!(
        context.get_selected_action(),
        None,
        "no root-drop target, no action"
    );
    assert!(log.take().is_empty());
    assert!(matches!(
        peers.source.run(drag_drop(&context, TIME)),
        Err(GdkDragError::UnsupportedProtocol(
            GdkDragProtocol::RootWindow
        ))
    ));
    // With GTK's root-drop target the suggested action is selected at once.
    let root_target = peers.offer("application/x-rootwindow-drop");
    let accepting = peers.begin(vec![root_target]);
    let sink = log.clone();
    accepting.connect_action_changed(move |action| sink.push(format!("root action {action:?}")));
    let (root, protocol) = peers
        .source
        .run(drag_find_window_for_screen(
            &accepting, None, &screen, 200, 400,
        ))
        .unwrap();
    peers
        .source
        .run(drag_motion(
            &accepting,
            root,
            protocol,
            200,
            400,
            Some(GdkDragAction::Move),
            accepting.get_actions(),
            TIME,
        ))
        .unwrap();
    assert_eq!(accepting.get_selected_action(), Some(GdkDragAction::Move));
    assert_eq!(log.take(), ["root action Some(Move)"]);
}

#[test]
fn a_second_drag_taking_xdnd_selection_cancels_the_first() {
    let mut peers = Peers::open();
    let offer = peers.offer("text/plain");
    let first = peers.begin(vec![offer]);
    let log = SignalLog::default();
    let sink = log.clone();
    first.connect_cancel(move |reason| sink.push(format!("first {reason:?}")));
    // Another application's drag takes the selection: the server sends the first SelectionClear
    // (a second window of the same client would not get one).
    let other_window = shown_toplevel(&peers.target, 120, 0, 50, 50);
    let other_pointer = peers
        .target
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    let offer = peers.offer("STRING");
    let second = peers
        .target
        .run(GdkDragContext::begin(
            &other_window,
            &other_pointer,
            vec![offer],
            GdkDragActions::new([GdkDragAction::Copy]),
            None,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    let source_id = peers.source_window.native_window().id();
    let cleared = next_raw(&peers.source, move |event| {
        matches!(event.kind, X11EventKind::SelectionCleared { owner_window, .. } if owner_window == source_id)
    })
    .expect("the first source loses XdndSelection");
    // Each context only takes its own clear.
    assert!(!peers.target.run(second.handle_event(&cleared)).unwrap());
    assert!(peers.source.run(first.handle_event(&cleared)).unwrap());
    assert_eq!(log.take(), ["first SelectionLost"]);
    assert_eq!(first.phase(), GdkDragPhase::Cancelled);
    assert_eq!(second.phase(), GdkDragPhase::Dragging);
    // A synthetic clear sent by a client is not a server ownership change.
    let mut forged = cleared.clone();
    forged.synthetic = true;
    assert!(!peers.source.run(first.handle_event(&forged)).unwrap());
}

#[test]
fn the_destination_refuses_malformed_enters_and_late_replies() {
    let mut peers = Peers::open();
    let offer = peers.offer("text/plain");
    let context = peers.begin(vec![offer]);
    let dest = peers.dest_window(None);
    peers.target.run(dest.register_dnd()).unwrap();
    let (found, protocol) = peers.find(&context);
    peers
        .source
        .run(drag_motion(
            &context,
            found,
            protocol,
            OVER_DEST.0,
            OVER_DEST.1,
            Some(GdkDragAction::Copy),
            context.get_actions(),
            TIME,
        ))
        .unwrap();
    let enter = peers.message_at(&dest, "XdndEnter").expect("XdndEnter");
    // An event that is not an XdndEnter, an old version and a zero source are refused.
    let position = peers
        .message_at(&dest, "XdndPosition")
        .expect("XdndPosition");
    assert!(
        peers
            .target
            .run(GdkDropContext::from_enter(&dest, &position))
            .is_err()
    );
    let mut old = enter.clone();
    if let X11EventKind::ClientMessage { data, .. } = &mut old.kind {
        data[4..8].copy_from_slice(&(2u32 << 24).to_le_bytes());
    }
    assert!(matches!(
        peers.target.run(GdkDropContext::from_enter(&dest, &old)),
        Err(GdkDragError::InvalidOffer)
    ));
    let mut anonymous = enter.clone();
    if let X11EventKind::ClientMessage { data, .. } = &mut anonymous.kind {
        data[0..4].copy_from_slice(&0u32.to_le_bytes());
    }
    assert!(matches!(
        peers
            .target
            .run(GdkDropContext::from_enter(&dest, &anonymous)),
        Err(GdkDragError::InvalidOffer)
    ));
    let other = peers.target.toplevel(0, 0, 5, 5);
    assert!(
        peers
            .target
            .run(GdkDropContext::from_enter(&other, &enter))
            .is_err(),
        "addressed to another window"
    );
    // A good enter: status works while entered, finish only after a drop.
    let drop = peers
        .target
        .run(GdkDropContext::from_enter(&dest, &enter))
        .unwrap();
    assert_eq!(drop.observation().phase, GdkDropPhase::Entered);
    assert!(matches!(
        peers.target.run(drop_finish(&drop, true, TIME)),
        Err(GdkDragError::InvalidState)
    ));
    peers.target.run(drag_status(&drop, None, TIME)).unwrap();
    assert!(peers.reply(&context, "XdndStatus"));
    assert_eq!(
        context.get_selected_action(),
        None,
        "a rejection selects nothing"
    );
    assert!(matches!(
        peers.source.run(drag_drop(&context, TIME)),
        Err(GdkDragError::InvalidState)
    ));
    // Once the destination window is gone its drop context refuses replies.
    peers.target.run(dest.destroy()).unwrap();
    assert!(
        peers
            .target
            .run(drag_status(&drop, Some(GdkDragAction::Copy), TIME))
            .is_err()
    );
    assert!(drop.observe_event(&position).is_err());
    peers.target.display.close();
    assert!(peers.target.run(drop_finish(&drop, false, TIME)).is_err());
}

#[test]
fn a_context_answers_its_state_after_cancel_close_and_drop() {
    let mut peers = Peers::open();
    let offer = peers.offer("text/plain");
    let context = peers.begin(vec![offer]);
    let dest = peers.dest_window(Some(5));
    let (found, protocol) = peers.find(&context);
    peers
        .source
        .run(drag_motion(
            &context,
            found,
            protocol,
            OVER_DEST.0,
            OVER_DEST.1,
            Some(GdkDragAction::Copy),
            context.get_actions(),
            TIME,
        ))
        .unwrap();
    let state = |context: &GdkDragContext| {
        (
            context.get_actions(),
            context.get_dest_window().map(X11PeerWindow::id),
            context.get_protocol(),
            context.get_suggested_action(),
            context.get_selected_action(),
            context
                .list_targets()
                .iter()
                .map(GdkAtom::name)
                .collect::<Vec<_>>(),
            context.get_source_window().native_window().id(),
            context
                .get_drag_window()
                .map(|icon| icon.native_window().id()),
        )
    };
    let before = state(&context);
    assert_eq!(before.1, Some(dest.native_window().id()));
    let device = context.get_device();
    let weak = context.downgrade();
    peers.source.display.close();
    assert_eq!(
        state(&context),
        before,
        "a closed display leaves the recorded state"
    );
    assert!(context.get_device() == device);
    assert!(
        peers
            .source
            .run(context.abort(GdkDragCancelReason::User, GDK_CURRENT_TIME))
            .is_err()
            || context.phase() == GdkDragPhase::Cancelled
    );
    assert!(peers.source.run(drag_drop(&context, TIME)).is_err());
    assert!(context.set_device(&device).is_err());
    assert!(
        peers
            .source
            .run(drag_motion(
                &context,
                None,
                GdkDragProtocol::None,
                1,
                1,
                None,
                context.get_actions(),
                TIME
            ))
            .is_err(),
        "no motion on a closed display"
    );
    assert!(peers.fake.name().starts_with(':'));
    // Dropping the last handle ends the context.
    drop(context);
    assert!(weak.upgrade().is_none());
}

#[test]
fn private_and_ask_actions_map_through_gdks_xdnd_action_table() {
    let mut peers = Peers::open();
    let pointer = peers.pointer();
    let offer = peers.offer("text/plain");
    let actions = GdkDragActions::new([
        GdkDragAction::Copy,
        GdkDragAction::Private,
        GdkDragAction::Ask,
    ]);
    let context = peers
        .source
        .run(GdkDragContext::begin(
            &peers.source_window,
            &pointer,
            vec![offer],
            actions,
            None,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    let log = SignalLog::default();
    let sink = log.clone();
    context.connect_action_changed(move |action| sink.push(format!("action {action:?}")));
    let dest = peers.dest_window(None);
    peers.target.run(dest.register_dnd()).unwrap();
    let (found, protocol) = peers.find(&context);
    let move_to = |x: i32, suggested: GdkDragAction, time: u32| {
        peers
            .source
            .run(drag_motion(
                &context,
                found,
                protocol,
                x,
                OVER_DEST.1,
                Some(suggested),
                actions,
                time,
            ))
            .unwrap()
    };
    move_to(OVER_DEST.0, GdkDragAction::Private, TIME);
    let enter = peers.message_at(&dest, "XdndEnter").unwrap();
    let drop = peers
        .target
        .run(GdkDropContext::from_enter(&dest, &enter))
        .unwrap();
    let position = peers.message_at(&dest, "XdndPosition").unwrap();
    drop.observe_event(&position).unwrap();
    // An incoming XdndActionPrivate reads as Copy on the destination, as GDK's table says.
    assert_eq!(drop.get_suggested_action(), Some(GdkDragAction::Copy));
    assert_eq!(
        drop.get_actions(),
        GdkDragActions::new([GdkDragAction::Copy])
    );
    // Accepting Private sends no action atom, so the source selects nothing.
    peers
        .target
        .run(drag_status(&drop, Some(GdkDragAction::Private), TIME))
        .unwrap();
    assert_eq!(drop.get_selected_action(), Some(GdkDragAction::Private));
    assert!(peers.reply(&context, "XdndStatus"));
    assert_eq!(context.get_selected_action(), None);
    assert!(log.take().is_empty(), "no change, no action-changed");
    // Ask travels both ways and is selected.
    move_to(OVER_DEST.0 + 1, GdkDragAction::Ask, TIME + 1);
    let position = peers.message_at(&dest, "XdndPosition").unwrap();
    drop.observe_event(&position).unwrap();
    assert_eq!(drop.get_suggested_action(), Some(GdkDragAction::Ask));
    peers
        .target
        .run(drag_status(&drop, Some(GdkDragAction::Ask), TIME + 1))
        .unwrap();
    assert!(peers.reply(&context, "XdndStatus"));
    assert_eq!(context.get_selected_action(), Some(GdkDragAction::Ask));
    assert_eq!(context.get_suggested_action(), Some(GdkDragAction::Ask));
    assert_eq!(log.take(), ["action Some(Ask)"]);
    assert_eq!(drop.old_action(), Some(GdkDragAction::Ask));
}

#[test]
fn disconnected_or_finished_contexts_emit_no_more_drag_signals() {
    let mut peers = Peers::open();
    let offer = peers.offer("text/plain");
    let context = peers.begin(vec![offer]);
    let log = SignalLog::default();
    let ids: Vec<_> = {
        let (action, performed, finished) = (log.clone(), log.clone(), log.clone());
        vec![
            context.connect_action_changed(move |value| action.push(format!("action {value:?}"))),
            context.connect_drop_performed(move |()| performed.push("performed".to_owned())),
            context.connect_dnd_finished(move |value| finished.push(format!("finished {value}"))),
        ]
    };
    let kept = log.clone();
    context.connect_dnd_finished(move |value| kept.push(format!("kept {value}")));
    for id in &ids {
        assert!(context.disconnect(*id));
        assert!(!context.disconnect(*id), "removed once");
    }
    let dest = peers.dest_window(Some(5));
    let (found, protocol) = peers.find(&context);
    peers
        .source
        .run(drag_motion(
            &context,
            found,
            protocol,
            OVER_DEST.0,
            OVER_DEST.1,
            Some(GdkDragAction::Copy),
            context.get_actions(),
            TIME,
        ))
        .unwrap();
    assert!(peers.message_at(&dest, "XdndEnter").is_some());
    let copy_atom = peers.target.atom("XdndActionCopy").id();
    peers.send_raw(&dest, "XdndStatus", [1, 0, 0, copy_atom]);
    assert!(peers.reply(&context, "XdndStatus"));
    peers.source.run(drag_drop(&context, TIME)).unwrap();
    peers.send_raw(&dest, "XdndFinished", [1, 0, 0, copy_atom]);
    assert!(peers.reply(&context, "XdndFinished"));
    assert_eq!(log.take(), ["kept true"], "only the connected handler ran");
    // After the finish, late status and finished messages are ignored and emit nothing.
    peers.send_raw(&dest, "XdndStatus", [1, 0, 0, 0]);
    assert!(!peers.reply(&context, "XdndStatus"));
    peers.send_raw(&dest, "XdndFinished", [0, 0, 0, 0]);
    assert!(!peers.reply(&context, "XdndFinished"));
    assert!(log.take().is_empty());
    assert_eq!(context.get_selected_action(), Some(GdkDragAction::Copy));
    // Handlers die with the context: their captured state is released.
    let probe = std::rc::Rc::new(());
    let held = probe.clone();
    context.connect_action_changed(move |_| {
        let _ = &held;
    });
    assert_eq!(std::rc::Rc::strong_count(&probe), 2);
    drop(context);
    assert_eq!(std::rc::Rc::strong_count(&probe), 1);
}
