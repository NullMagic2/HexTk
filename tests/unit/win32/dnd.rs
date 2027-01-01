use super::*;

#[test]
fn ole_drop_effects_respect_windows_modifier_conventions() {
    let all = gdk_actions_to_ole_effect(GdkDragActions::new([
        GdkDragAction::Copy,
        GdkDragAction::Move,
        GdkDragAction::Link,
    ]));
    assert_eq!(all, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK);
    assert_eq!(resolve_drop_effect(all, MK_CONTROL, None), DROPEFFECT_COPY);
    assert_eq!(resolve_drop_effect(all, MK_SHIFT, None), DROPEFFECT_MOVE);
    assert_eq!(resolve_drop_effect(all, MK_CONTROL | MK_SHIFT, None), DROPEFFECT_LINK);
    assert_eq!(resolve_drop_effect(all, MK_ALT, None), DROPEFFECT_LINK);
    assert_eq!(resolve_drop_effect(all, 0, Some(GdkDragAction::Move)), DROPEFFECT_MOVE);
    assert_eq!(ole_effect_to_gdk_action(DROPEFFECT_LINK), Some(GdkDragAction::Link));
}

#[test]
fn hdrop_uri_list_round_trip_handles_spaces_unicode_and_unc() {
    let uri_list = "file:///C:/Users/Alice/My%20Docs/relat%C3%B3rio.pdf\r\nfile://fileserver/share/logo.png\r\n";
    let hdrop = encode_hdrop_from_uri_list(uri_list);
    assert!(hdrop.len() > size_of::<DropFiles>());
    let decoded = decode_hdrop_to_uri_list(&hdrop).unwrap();
    assert_eq!(decoded, uri_list);
}

#[test]
fn win32_dnd_bridge_fans_out_events_and_clears_offer_on_leave() {
    let bridge = Win32DndBridge::default();
    let seen = Arc::new(Mutex::new(0usize));
    let seen_clone = Arc::clone(&seen);
    let id = bridge.add_event_listener(Arc::new(move |_| {
        *seen_clone.lock().unwrap() += 1;
    }));

    let mut payloads = BTreeMap::new();
    payloads.insert("text/uri-list".to_owned(), b"file:///C:/test.txt\r\n".to_vec());
    bridge.set_active_offer_payloads(payloads);
    bridge.emit(Win32DndEvent::Enter {
        win_id: 3,
        x: 20,
        y: 40,
        mimes: vec!["text/uri-list".to_owned()],
        allowed_actions: GdkDragActions::new([GdkDragAction::Copy]),
    });
    assert_eq!(bridge.read_offer_data("text/uri-list").unwrap(), b"file:///C:/test.txt\r\n");

    bridge.emit(Win32DndEvent::Leave { win_id: 3 });
    assert!(bridge.read_offer_data("text/uri-list").is_none());
    assert_eq!(*seen.lock().unwrap(), 2);
    assert!(bridge.remove_event_listener(id));
}
