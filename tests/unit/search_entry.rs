use super::*;
use crate::accelerator::{ACCEL_CONTROL, ACCEL_SHIFT};
use crate::gdk_event::GdkEvent;
use std::cell::Cell;
use std::rc::Rc;

fn controlled_search() -> (SearchEntry, Rc<Cell<u64>>) {
    let now = Rc::new(Cell::new(1_000_000_000u64));
    let clk = now.clone();
    let search = SearchEntry::new(move || clk.get()).unwrap();
    search.widget().set_visible(true).unwrap();
    (search, now)
}

#[test]
fn debounce_150ms_rapid_edits_activate_flush_and_clear_without_duplicate() {
    let (search, now) = controlled_search();
    let events = Rc::new(RefCell::new(Vec::<(SearchEntryChangeReason, String)>::new()));
    let evs = events.clone();
    let weak = search.downgrade();
    search.connect_search_changed(move |r| {
        let txt = weak.upgrade().map(|s| s.entry().editable().text()).unwrap_or_default();
        evs.borrow_mut().push((*r, txt));
    });

    // Typing before 150 ms must not fire yet.
    search.entry().set_text("M").unwrap();
    assert_eq!(search.entry().get_icon_name(EntryIconPosition::Secondary).as_deref(), Some(SEARCH_CLEAR_ICON));
    assert!(!search.advance(now.get() + 100_000_000).unwrap());
    assert!(events.borrow().is_empty());

    // Rapid edit resets deadline to t_new + 150 ms.
    now.set(now.get() + 100_000_000);
    search.entry().set_text("Meeting").unwrap();
    assert!(!search.advance(now.get() + 149_999_999).unwrap());
    assert!(events.borrow().is_empty());

    // Exactly at 150 ms fires once, then stays idle.
    assert!(search.advance(now.get() + SEARCH_ENTRY_DELAY_NS).unwrap());
    assert_eq!(events.borrow().len(), 1);
    assert!(matches!(events.borrow()[0].0, SearchEntryChangeReason::Deadline(_)));
    assert_eq!(events.borrow()[0].1, "Meeting");
    assert!(!search.advance(now.get() + 500_000_000).unwrap());
    assert_eq!(events.borrow().len(), 1);

    // Activation flushes pending edit immediately with no delayed duplicate.
    now.set(now.get() + 600_000_000);
    search.entry().set_text("Meeting notes").unwrap();
    search.entry().activate().unwrap();
    assert_eq!(events.borrow().len(), 2);
    assert_eq!(events.borrow()[1].1, "Meeting notes");
    assert!(!search.advance(now.get() + SEARCH_ENTRY_DELAY_NS + 1).unwrap());
    assert_eq!(events.borrow().len(), 2);

    // Clearing while pending emits ONE immediate EmptyText and no delayed duplicate.
    now.set(now.get() + 800_000_000);
    search.entry().set_text("Pending query").unwrap();
    search.clear().unwrap();
    assert_eq!(search.entry().get_icon_name(EntryIconPosition::Secondary), None);
    assert_eq!(events.borrow().len(), 3);
    assert_eq!(events.borrow()[2], (SearchEntryChangeReason::EmptyText, String::new()));
    assert!(!search.advance(now.get() + SEARCH_ENTRY_DELAY_NS + 1).unwrap());
    assert_eq!(events.borrow().len(), 3);
}

#[test]
fn shortcuts_disabled_guards_and_destroy_with_pending_timer() {
    let (search, now) = controlled_search();
    let actions = Rc::new(RefCell::new(Vec::<SearchEntryActionKind>::new()));
    for (connect, _) in [(0, ()), (1, ()), (2, ())] {
        let a = actions.clone();
        match connect {
            0 => { search.connect_stop_search(move |k| a.borrow_mut().push(*k)); }
            1 => { search.connect_next_match(move |k| a.borrow_mut().push(*k)); }
            _ => { search.connect_previous_match(move |k| a.borrow_mut().push(*k)); }
        }
    }
    let key = |kv, mods| {
        let mut ev = GdkEvent::new(GdkEventType::KeyPress);
        ev.set_payload(crate::gdk_event::GdkEventPayload::Key {
            time: 1,
            state: mods,
            keyval: kv,
            hardware_keycode: 0,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        }).unwrap();
        ev
    };
    assert!(search.dispatch_binding_event(&key(SEARCH_STOP_KEYVAL, 0)));
    assert!(search.dispatch_binding_event(&key(b'g' as u32, ACCEL_CONTROL)));
    assert!(search.dispatch_binding_event(&key(b'G' as u32, ACCEL_CONTROL | ACCEL_SHIFT)));
    assert_eq!(
        *actions.borrow(),
        vec![
            SearchEntryActionKind::StopSearch,
            SearchEntryActionKind::NextMatch,
            SearchEntryActionKind::PreviousMatch,
        ]
    );

    // Disabled SearchEntry rejects clear() and emit_user_action().
    search.entry().set_text("Locked").unwrap();
    search.widget().set_sensitive(false).unwrap();
    assert!(search.clear().is_err());
    assert!(search.emit_user_action(SearchEntryActionKind::NextMatch).is_err());
    assert_eq!(search.entry().editable().text(), "Locked");

    // Re-enable, leave pending deadline, then destroy: advance returns Destroyed and never emits.
    search.widget().set_sensitive(true).unwrap();
    let fired = Rc::new(Cell::new(0usize));
    let f = fired.clone();
    search.connect_search_changed(move |_| f.set(f.get() + 1));
    now.set(now.get() + 10_000_000);
    search.entry().set_text("Dying").unwrap();
    search.widget().destroy();
    assert!(search.advance(now.get() + SEARCH_ENTRY_DELAY_NS + 1).is_err());
    assert_eq!(fired.get(), 0);
}
