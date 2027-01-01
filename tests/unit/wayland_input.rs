use super::*;

#[test]
fn key_repeat_obeys_delay_release_focus_and_rate() {
    use std::time::{Duration, Instant};
    let mut repeat = KeyRepeat::default();
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    let mut key = X11InputEvent {
        kind: X11InputKind::KeyPress, detail: 116, window: 8, root: 1, child: 0,
        time_ms: 10, root_x: 0, root_y: 0, x: 0, y: 0, state: 0, same_screen: true,
    };
    repeat.configure(25, 400);
    repeat.key(key, true, 0, now);
    assert!(repeat.due(at(399), Some(8), 0).is_none());
    let event = repeat.due(at(400), Some(8), 1).unwrap();
    assert_eq!((event.time_ms, event.state), (410, 1));
    assert!(repeat.due(at(439), Some(8), 0).is_none());
    assert!(repeat.due(at(440), Some(8), 0).is_some());
    assert!(repeat.due(at(900), Some(8), 0).is_some());
    assert!(repeat.due(at(901), Some(8), 0).is_none());
    repeat.key(X11InputEvent { kind: X11InputKind::KeyRelease, ..key }, false, 0, at(902));
    assert!(repeat.due(at(960), Some(8), 0).is_none());
    for detail in [22, 38, 65, 111, 113, 114, 116, 119] {
        key.detail = detail;
        repeat.key(key, true, 0, now);
        assert!(repeat.due(at(400), Some(8), 0).is_some());
        assert!(repeat.due(at(450), None, 0).is_none());
        assert!(repeat.due(at(500), Some(8), 0).is_none());
    }
    key.detail = 38;
    repeat.key(key, false, 0, now);
    assert!(repeat.due(at(400), Some(8), 0).is_none());
    repeat.key(X11InputEvent { state: 4, ..key }, true, 0, now);
    assert!(repeat.due(at(400), Some(8), 4).is_none());
    repeat.key(X11InputEvent { state: 4, detail: 22, ..key }, true, 0, now);
    assert!(repeat.due(at(400), Some(8), 4).is_some());
    for (detail, sym) in [(113, 0xff51), (114, 0xff53)] {
        key.detail = detail;
        key.state = ACCEL_ALT as u16;
        repeat.key(key, true, sym, now);
        assert!(repeat.due(at(400), Some(8), key.state).is_some());
        assert!(repeat.due(at(440), Some(8), key.state | ACCEL_SHIFT as u16).is_some());
        assert!(repeat.due(at(480), Some(8), 0).is_none());
    }
    repeat.key(key, true, 0xff52, now);
    assert!(repeat.due(at(400), Some(8), key.state).is_none());
    repeat.configure(0, 400);
    repeat.key(key, true, 0, now);
    assert!(repeat.due(at(500), Some(8), 0).is_none());
}

#[test]
fn history_shortcuts_repeat_until_the_chord_changes() {
    use crate::accelerator::ACCEL_LOCK;
    use std::time::{Duration, Instant};
    let mut repeat = KeyRepeat::default();
    repeat.configure(25, 400);
    let now = Instant::now();
    let at = |ms| now + Duration::from_millis(ms);
    // A remapped key should follow its symbol, not its physical position.
    let mut key = X11InputEvent {
        kind: X11InputKind::KeyPress, detail: 38, window: 8, root: 1, child: 0,
        time_ms: 10, root_x: 0, root_y: 0, x: 0, y: 0, state: 0, same_screen: true,
    };
    for (symbol, extra) in [('z', 0), ('y', 0), ('z', ACCEL_SHIFT), ('Y', ACCEL_LOCK)] {
        key.state = (ACCEL_CONTROL | extra) as u16;
        repeat.key(key, true, symbol.into(), now);
        assert!(repeat.due(at(399), Some(8), key.state).is_none());
        for ms in [400, 440] {
            let event = repeat.due(at(ms), Some(8), key.state).unwrap();
            assert_eq!((event.detail, event.state), (key.detail, key.state));
        }
        assert!(repeat.due(at(480), Some(8), 0).is_none());
        assert!(repeat.due(at(520), Some(8), key.state).is_none());
    }
    for (symbol, extra) in [('s', 0), ('v', 0), ('y', ACCEL_SHIFT), ('z', ACCEL_ALT), ('z', ACCEL_MOD4)] {
        key.state = (ACCEL_CONTROL | extra) as u16;
        repeat.key(key, true, symbol.into(), now);
        assert!(repeat.due(at(400), Some(8), key.state).is_none());
    }
    key.state = (ACCEL_CONTROL | ACCEL_SHIFT) as u16;
    repeat.key(key, true, 'z'.into(), now);
    assert!(repeat.due(at(400), Some(8), ACCEL_CONTROL as u16).is_none());
}

#[test]
fn wayland_dnd_bridge_fans_out_to_multiple_listeners_and_caps_queue() {
    let bridge = WaylandDndBridge::default();
    let seen_a = Arc::new(Mutex::new(Vec::new()));
    let seen_b = Arc::new(Mutex::new(Vec::new()));
    let seen_cb = Arc::new(Mutex::new(Vec::new()));

    let a_clone = Arc::clone(&seen_a);
    let id_a = bridge.add_event_listener(Arc::new(move |ev| {
        a_clone.lock().unwrap().push(ev);
    }));
    let b_clone = Arc::clone(&seen_b);
    let id_b = bridge.add_event_listener(Arc::new(move |ev| {
        b_clone.lock().unwrap().push(ev);
    }));
    let cb_clone = Arc::clone(&seen_cb);
    bridge.set_event_callback(Some(Arc::new(move |ev| {
        cb_clone.lock().unwrap().push(ev);
    })));
    assert_ne!(id_a, 0);
    assert_ne!(id_b, 0);
    assert_ne!(id_a, id_b);

    let seq = vec![
        WaylandDndEvent::Enter {
            window_id: 7,
            serial: 99,
            x: 12.5,
            y: 34.25,
            mimes: vec!["text/uri-list".to_owned()],
            source_actions: WL_DND_ACTION_COPY,
            selected_action: WL_DND_ACTION_COPY,
        },
        WaylandDndEvent::Motion {
            window_id: 7,
            time_ms: 120,
            x: 20.0,
            y: 40.0,
        },
        WaylandDndEvent::Drop { window_id: 7 },
        WaylandDndEvent::Leave { window_id: 7 },
    ];
    for ev in &seq {
        bridge.emit_event(ev.clone());
    }

    assert_eq!(*seen_a.lock().unwrap(), seq);
    assert_eq!(*seen_b.lock().unwrap(), seq);
    assert_eq!(*seen_cb.lock().unwrap(), seq);
    assert_eq!(bridge.poll_events(), seq);
    assert!(bridge.poll_events().is_empty());

    assert!(bridge.remove_event_listener(id_a));
    assert!(!bridge.remove_event_listener(id_a));
    bridge.emit_event(WaylandDndEvent::Leave { window_id: 7 });
    assert_eq!(seen_a.lock().unwrap().len(), 4);
    assert_eq!(seen_b.lock().unwrap().len(), 5);
    assert_eq!(seen_cb.lock().unwrap().len(), 5);
    let _ = bridge.poll_events();

    assert!(bridge.remove_event_listener(id_b));
    bridge.set_event_callback(None);
    for i in 0..1200u32 {
        bridge.emit_event(WaylandDndEvent::Motion {
            window_id: 7,
            time_ms: i,
            x: f64::from(i),
            y: 0.0,
        });
    }
    let drained = bridge.poll_events();
    assert_eq!(drained.len(), 1024);
    assert_eq!(
        drained.first(),
        Some(&WaylandDndEvent::Motion {
            window_id: 7,
            time_ms: 176,
            x: 176.0,
            y: 0.0,
        })
    );
}
