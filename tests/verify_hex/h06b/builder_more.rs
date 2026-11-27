//! Module: hex_toolkit.tests.verify_hex.h06b.builder_more
//! Purpose: Prove reentrant callback resolution, SearchBar and Calendar construction, Box
//! center packing and the Entry delete-from-cursor hook of the UI Builder.
//! Created: 2026-11-24
//! Architecture: Inline UI strings load through Builder; resolvers run application code that
//! re-enters the builder (recursive connect, destroy, new additions) and the outcome is read
//! back from the published concrete widgets and recorded hook events.

use crate::hex_h06b_support::{Log, get, ui};
use hex_toolkit::builder::{
    Builder, BuilderCalendarContext, BuilderCallback, BuilderError, BuilderSignalDetail,
    BuilderSignalEvent,
};
use hex_toolkit::calendar::{Calendar, CalendarDate};
use hex_toolkit::entry::{Entry, EntryDeleteType};
use hex_toolkit::search_bar::SearchBar;
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxPack};
use std::cell::Cell;
use std::rc::Rc;

fn recorder(log: &Log) -> BuilderCallback {
    let sink = log.clone();
    Rc::new(move |event: &BuilderSignalEvent| {
        sink.push(format!(
            "{}@{}",
            event.signal,
            event.object_id.clone().unwrap_or_default()
        ));
    })
}

#[test]
fn resolvers_reentering_the_builder_neither_duplicate_nor_lose_hooks() {
    let builder = Builder::from_string(&ui(
        r#"<object class="GtkButton" id="a"><signal name="clicked" handler="h"/></object>
           <object class="GtkButton" id="b"><signal name="clicked" handler="h"/></object>"#,
    ))
    .unwrap();
    let log = Log::default();
    let inner = Cell::new(None);
    let reentrant = builder.clone();
    let added = Cell::new(false);
    let connections = builder
        .connect_signals_full(|description| {
            if inner.get().is_none() {
                let nested = reentrant.connect_signals().ok().map(|list| list.len());
                inner.set(Some(nested));
            }
            if !added.replace(true) {
                reentrant
                    .add_from_string(&ui(
                        r#"<object class="GtkButton" id="late"><signal name="clicked" handler="h"/></object>"#,
                    ))
                    .expect("reentrant additions publish");
            }
            assert!(description.handler == "h");
            Ok(recorder(&log))
        })
        .unwrap();
    assert_eq!(
        inner.get(),
        Some(Some(0)),
        "a recursive connect finds the pending descriptors already taken"
    );
    assert_eq!(connections.len(), 2, "each descriptor connects once");
    get::<Button>(&builder, "a").clicked().unwrap();
    get::<Button>(&builder, "b").clicked().unwrap();
    get::<Button>(&builder, "late").clicked().unwrap();
    assert_eq!(log.take(), ["clicked@a", "clicked@b"]);
    builder.add_callback_symbol("h", recorder(&log)).unwrap();
    let later = builder.connect_signals().unwrap();
    assert_eq!(
        later.len(),
        1,
        "the reentrant addition stays pending for the next connect"
    );
    get::<Button>(&builder, "late").clicked().unwrap();
    get::<Button>(&builder, "a").clicked().unwrap();
    assert_eq!(
        log.take(),
        ["clicked@late", "clicked@a"],
        "no duplicate hook on a"
    );

    let doomed = Builder::from_string(&ui(
        r#"<object class="GtkButton" id="x"><signal name="clicked" handler="h"/></object>
           <object class="GtkButton" id="y"><signal name="clicked" handler="h"/></object>"#,
    ))
    .unwrap();
    let victim = get::<Button>(&doomed, "x");
    let outcome = doomed.connect_signals_full(|_| {
        victim.widget().destroy();
        Ok(recorder(&log))
    });
    match outcome {
        Ok(connections) => {
            assert_eq!(connections.len(), 1, "the destroyed source gets no hook");
            get::<Button>(&doomed, "y").clicked().unwrap();
            assert_eq!(log.take(), ["clicked@y"]);
        }
        Err(_) => {
            doomed.add_callback_symbol("h", recorder(&log)).unwrap();
            let retry = doomed.connect_signals().unwrap();
            assert_eq!(
                retry.len(),
                1,
                "the rolled-back live descriptor connects once"
            );
            get::<Button>(&doomed, "y").clicked().unwrap();
            assert_eq!(log.take(), ["clicked@y"]);
        }
    }
    assert!(
        victim.clicked().is_err(),
        "the destroyed source refuses activation"
    );
    let refused = Builder::from_string(&ui(
        r#"<object class="GtkButton" id="r"><signal name="clicked" handler="h"/></object>"#,
    ))
    .unwrap();
    assert!(
        refused
            .connect_signals_full(|description| Err(BuilderError::MissingCallback(
                description.handler.to_owned()
            )))
            .is_err()
    );
    refused.add_callback_symbol("h", recorder(&log)).unwrap();
    assert_eq!(
        refused.connect_signals().unwrap().len(),
        1,
        "a refusing resolver restores the descriptor"
    );
}

#[test]
fn search_bars_build_with_policies_entry_children_and_explicit_hooks() {
    let builder = Builder::from_string(&ui(r#"<object class="GtkSearchBar" id="bar">
             <property name="show-close-button">True</property>
             <property name="search-mode-enabled">True</property>
             <property name="visible">True</property>
             <signal name="notify::search-mode-enabled" handler="record"/>
             <signal name="notify::show-close-button" handler="record"/>
             <child><object class="GtkEntry" id="entry"/></child>
           </object>"#))
    .unwrap();
    let bar = get::<SearchBar>(&builder, "bar");
    assert!(bar.search_mode() && bar.show_close_button());
    assert!(bar.widget().is_visible());
    assert_eq!(
        bar.close_button().label(),
        "",
        "the close button has an empty caption"
    );
    let entry = builder.get_widget("entry").unwrap();
    let content = bar.content_box().snapshot();
    assert_eq!(
        content.children.len(),
        1,
        "the entry enters the owned center box"
    );
    assert!(
        content.children[0].object.shares_object_with(&entry),
        "admitted entry"
    );
    let log = Log::default();
    builder
        .add_callback_symbol("record", recorder(&log))
        .unwrap();
    let connections = builder.connect_signals().unwrap();
    assert_eq!(connections.len(), 2);
    bar.set_search_mode(false).unwrap();
    bar.set_search_mode(false).unwrap();
    bar.set_show_close_button(false).unwrap();
    assert_eq!(
        log.take(),
        [
            "notify::search-mode-enabled@bar",
            "notify::show-close-button@bar"
        ],
        "changed-only, in commit order"
    );
    for bad in [
        r#"<object class="GtkSearchBar" id="x"><property name="show-close-button">maybe</property></object>"#,
        r#"<object class="GtkSearchBar" id="x"><child type="tab"><object class="GtkEntry"/></child></object>"#,
        r#"<object class="GtkSearchBar" id="x"><child><object class="GtkEntry"/><packing><property name="bogus">1</property></packing></child></object>"#,
    ] {
        let fresh = Builder::new();
        assert!(fresh.add_from_string(&ui(bad)).is_err(), "{bad}");
        assert!(fresh.get_objects().is_empty());
    }
    // The caller keeps the published object record; hooks upgrade it, not the concrete clone.
    let record = builder.get_widget("bar").unwrap();
    let weak = builder.downgrade();
    drop(builder);
    assert!(weak.upgrade().is_none());
    bar.set_search_mode(true).unwrap();
    assert_eq!(
        log.take(),
        ["notify::search-mode-enabled@bar"],
        "hooks outlive the builder"
    );
    bar.widget().destroy();
    let _ = bar.set_search_mode(false);
    assert!(log.take().is_empty(), "a destroyed bar delivers nothing");
    assert!(
        connections
            .iter()
            .all(|connection| !connection.disconnect())
    );
    drop(record);
}

#[test]
fn calendars_need_the_caller_date_context_and_apply_selectors_in_order() {
    let xml = ui(r#"<object class="GtkCalendar" id="c">
             <property name="year">2020</property>
             <property name="month">1</property>
             <property name="day">29</property>
             <property name="show-heading">False</property>
             <property name="detail-width-chars">3</property>
             <signal name="day-selected" handler="record"/>
             <signal name="notify::month" handler="record"/>
           </object>"#);
    let plain = Builder::new();
    assert!(
        plain.add_from_string(&xml).is_err(),
        "a calendar needs an explicit initial date and week start"
    );
    assert!(plain.get_objects().is_empty());
    let context = BuilderCalendarContext {
        date: CalendarDate {
            year: 2024,
            month: 6,
            day: 30,
        },
        week_start: 1,
    };
    let builder = Builder::from_string_with_calendar_context(&xml, context).unwrap();
    let calendar = get::<Calendar>(&builder, "c");
    let date = calendar.date();
    assert_eq!(
        (date.year, date.month, date.day),
        (2020, 1, 29),
        "year, month and day apply in XML order over the context date"
    );
    assert!(
        !calendar
            .display_options()
            .contains(hex_toolkit::calendar::CalendarDisplayOptions::SHOW_HEADING)
    );
    assert_eq!(calendar.detail_width_chars(), 3);
    let log = Log::default();
    builder
        .add_callback_symbol("record", recorder(&log))
        .unwrap();
    assert_eq!(builder.connect_signals().unwrap().len(), 2);
    calendar.select_day(3).unwrap();
    calendar.select_month(4, 2020).unwrap();
    let events = log.take();
    assert!(events.contains(&"day-selected@c".to_owned()), "{events:?}");
    assert!(events.contains(&"notify::month@c".to_owned()), "{events:?}");
    for bad in [
        r#"<object class="GtkCalendar" id="x"><property name="year">-1</property></object>"#,
        r#"<object class="GtkCalendar" id="x"><property name="show-heading">perhaps</property></object>"#,
        r#"<object class="GtkCalendar" id="x"><property name="detail-width-chars">wide</property></object>"#,
    ] {
        let fresh = Builder::new_with_calendar_context(context);
        assert!(fresh.add_from_string(&ui(bad)).is_err(), "{bad}");
        assert!(fresh.get_objects().is_empty());
    }
    calendar.widget().destroy();
    assert!(calendar.select_day(5).is_err());
    assert!(log.take().is_empty());
}

#[test]
fn box_center_children_take_validated_packing_and_refuse_replacement() {
    let builder = Builder::from_string(&ui(
        r#"<object class="GtkBox" id="row">
             <child><object class="GtkLabel" id="first"/></child>
             <child type="center"><object class="GtkLabel" id="middle"/>
               <packing><property name="expand">True</property><property name="padding">2</property><property name="pack-type">end</property></packing></child>
           </object>"#,
    ))
    .unwrap();
    let row = get::<WidgetBox>(&builder, "row");
    let middle = get::<Label>(&builder, "middle");
    let middle_object = builder.get_widget("middle").unwrap();
    let snapshot = row.snapshot();
    let center = snapshot
        .children
        .iter()
        .find(|child| Some(child.id) == snapshot.center)
        .expect("a center child");
    assert!(center.object.shares_object_with(&middle_object));
    assert!(center.packing.expand && center.packing.padding == 2);
    assert_eq!(center.packing.pack, WidgetBoxPack::End);
    assert!(
        row.center_widget()
            .is_some_and(|object| object.shares_object_with(&middle_object))
    );
    // A second center child replaces the first, as gtk_box_set_center_widget removes it.
    let replaced = Builder::from_string(&ui(
        r#"<object class="GtkBox" id="x"><child type="center"><object class="GtkLabel" id="old"/></child><child type="center"><object class="GtkLabel" id="new"/></child></object>"#,
    ))
    .unwrap();
    let replaced_box = get::<WidgetBox>(&replaced, "x");
    assert_eq!(
        replaced_box.snapshot().children.len(),
        1,
        "the old center is removed"
    );
    assert!(
        replaced_box
            .center_widget()
            .is_some_and(|object| object.shares_object_with(&replaced.get_widget("new").unwrap()))
    );
    assert!(
        !get::<Label>(&replaced, "old")
            .widget()
            .has_container_parent()
    );
    let fresh = Builder::new();
    let bad = r#"<object class="GtkBox" id="x"><child type="center"><object class="GtkLabel"/><packing><property name="padding">-4</property></packing></child></object>"#;
    assert!(fresh.add_from_string(&ui(bad)).is_err(), "{bad}");
    assert!(fresh.get_objects().is_empty());
    drop(builder);
    row.widget().destroy();
    assert!(
        row.center_widget().is_none(),
        "destroy removes the center child"
    );
    assert!(middle.widget().is_destroyed());
}

#[test]
fn delete_from_cursor_hooks_observe_actions_and_retire_with_the_entry() {
    let builder = Builder::from_string(&ui(
        r#"<object class="GtkEntry" id="e"><property name="visible">True</property><property name="text">abcd</property><signal name="delete-from-cursor" handler="record"/></object>"#,
    ))
    .unwrap();
    let entry = get::<Entry>(&builder, "e");
    let details = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = details.clone();
    builder
        .add_callback_symbol(
            "record",
            Rc::new(move |event: &BuilderSignalEvent| {
                if let BuilderSignalDetail::EntryDeleteFromCursor(request) = &event.detail {
                    sink.borrow_mut()
                        .push(format!("{:?} {}", request.kind, request.count));
                }
            }),
        )
        .unwrap();
    let connections = builder.connect_signals().unwrap();
    assert_eq!(connections.len(), 1);
    entry.editable().set_position(Some(0));
    entry
        .delete_from_cursor(EntryDeleteType::Characters, 2)
        .unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "cd",
        "the default action ran after the hook"
    );
    assert_eq!(*details.borrow(), ["Characters 2"]);
    assert!(connections[0].disconnect());
    entry
        .delete_from_cursor(EntryDeleteType::Characters, 1)
        .unwrap();
    assert_eq!(details.borrow().len(), 1, "disconnected");
    assert!(!connections[0].disconnect());
    let fresh = Builder::from_string(&ui(
        r#"<object class="GtkEntry" id="e"><property name="text">abcd</property><signal name="delete-from-cursor" handler="record"/></object>"#,
    ))
    .unwrap();
    let count = Rc::new(Cell::new(0));
    let counter = count.clone();
    fresh
        .add_callback_symbol(
            "record",
            Rc::new(move |_: &BuilderSignalEvent| counter.set(counter.get() + 1)),
        )
        .unwrap();
    fresh.connect_signals().unwrap();
    let doomed = get::<Entry>(&fresh, "e");
    doomed.widget().destroy();
    assert!(
        doomed
            .delete_from_cursor(EntryDeleteType::Characters, 1)
            .is_err()
    );
    assert_eq!(count.get(), 0, "a destroyed entry emits no action");
}
