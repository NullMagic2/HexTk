//! Module: hex_toolkit.tests.verify_gtk.k07.signals
//! Purpose: Prove the dispatch and re-entrancy of GtkStyleContext::changed (handler order, a
//! handler editing the emitting context, a self-disconnecting handler, a widget's context
//! across the widget's destroy) and GtkIconTheme::changed (a handler editing the theme)
//! against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/signals.out (V/probes/gtk-k07/signals.c); logs are handler letters in
//! call order. GTK validates a widget's context and emits changed only when its computed style
//! changes; that difference is kept in an ignored test.

use crate::gtk_k07_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::icon_theme::IconTheme;
use hex_toolkit::style_context::{StyleContext, StyleEnvironment};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/signals.out");

fn standalone(name: &str) -> StyleContext {
    let display = GdkDisplay::new(name).unwrap();
    let screen = GdkScreen::new(&display, 0, &format!("{name}.0")).unwrap();
    StyleContext::new_for_screen(&screen, &StyleEnvironment::new()).unwrap()
}

fn take(log: &RefCell<String>) -> String {
    format!("[{}]", log.replace(String::new()))
}

#[test]
fn changed_handlers_run_in_order_reenter_and_disconnect_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("StyleContext changed dispatch");
    let log = Rc::new(RefCell::new(String::new()));
    let c = standalone(":gtk-k07-signals-a");
    let reentered = Rc::new(Cell::new(0));
    let (sink, count, weak) = (log.clone(), reentered.clone(), c.downgrade());
    c.connect_changed(move |_| {
        sink.borrow_mut().push('A');
        if count.replace(count.get() + 1) == 0 {
            if let Some(context) = weak.upgrade() {
                context.add_class("k07-re").unwrap();
            }
        }
    });
    let sink = log.clone();
    c.connect_changed(move |_| sink.borrow_mut().push('B'));
    c.add_class("k07-x").unwrap();
    let want = |key: &str| table.want(key).to_owned();
    sweep.check(
        "changed",
        "reentrant add_class",
        take(&log),
        want("changed|reentrant add_class"),
    );
    sweep.check(
        "changed",
        "class kept",
        c.has_class("k07-re").to_string(),
        want("changed|class kept"),
    );
    c.invalidate();
    sweep.check(
        "changed",
        "after reentrancy",
        take(&log),
        want("changed|after reentrancy"),
    );

    let c2 = standalone(":gtk-k07-signals-b");
    let slot = Rc::new(Cell::new(None));
    let (sink, own, weak) = (log.clone(), slot.clone(), c2.downgrade());
    let id = c2.connect_changed(move |_| {
        sink.borrow_mut().push('S');
        if let (Some(context), Some(id)) = (weak.upgrade(), own.take()) {
            context.disconnect_changed(id);
        }
    });
    slot.set(Some(id));
    let sink = log.clone();
    c2.connect_changed(move |_| sink.borrow_mut().push('B'));
    c2.invalidate();
    sweep.check(
        "changed",
        "self disconnect first",
        take(&log),
        want("changed|self disconnect first"),
    );
    c2.invalidate();
    sweep.check(
        "changed",
        "self disconnect second",
        take(&log),
        want("changed|self disconnect second"),
    );
    sweep.finish();
}

#[test]
fn widget_context_invalidates_after_its_widget_is_destroyed() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("StyleContext changed across destroy");
    let label = Label::new("k07");
    let owned = OwnedWidget::new(label.clone());
    let _placed = scene.place(&owned, Phase::Mapped);
    let context = label.widget().get_style_context().unwrap();
    let log = Rc::new(RefCell::new(String::new()));
    let sink = log.clone();
    context.connect_changed(move |_| sink.borrow_mut().push('B'));
    label.widget().destroy();
    log.replace(String::new());
    context.invalidate();
    sweep.check(
        "widget changed",
        "invalidate after destroy",
        take(&log),
        table
            .want("widget changed|invalidate after destroy")
            .to_owned(),
    );
    sweep.finish();
}

#[test]
#[ignore = "open bug: a widget's style context emits changed on every class edit and once on the widget's destroy; GTK validates widget contexts and emits changed only when the computed style changes (probe rows widget changed|live add_class, |destroy, |add_class after destroy)"]
fn widget_context_emits_changed_only_for_style_changes() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("widget context changed");
    let label = Label::new("k07");
    let owned = OwnedWidget::new(label.clone());
    let _placed = scene.place(&owned, Phase::Mapped);
    let context = label.widget().get_style_context().unwrap();
    let log = Rc::new(RefCell::new(String::new()));
    let sink = log.clone();
    context.connect_changed(move |_| sink.borrow_mut().push('B'));
    context.add_class("k07-live").unwrap();
    sweep.check(
        "widget changed",
        "live add_class",
        take(&log),
        table.want("widget changed|live add_class").to_owned(),
    );
    label.widget().destroy();
    sweep.check(
        "widget changed",
        "destroy",
        take(&log),
        table.want("widget changed|destroy").to_owned(),
    );
    context.add_class("k07-dead").unwrap();
    sweep.check(
        "widget changed",
        "add_class after destroy",
        take(&log),
        table
            .want("widget changed|add_class after destroy")
            .to_owned(),
    );
    sweep.finish();
}

#[test]
fn icon_theme_changed_handler_may_edit_the_theme() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("IconTheme changed re-entrancy");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/verify_gtk/k07/icons");
    let theme = IconTheme::new();
    theme
        .set_search_path(std::slice::from_ref(&fixture))
        .unwrap();
    theme.set_custom_theme(Some("K07Theme")).unwrap();
    assert!(theme.has_icon("k07-copy"));
    let calls = Rc::new(Cell::new(0));
    let (count, weak_fixture) = (calls.clone(), fixture.clone());
    let source = theme.clone();
    theme.connect_changed(move |_| {
        count.set(count.get() + 1);
        if count.get() == 1 {
            source.has_icon("k07-copy");
            source
                .append_search_path(&weak_fixture.join("k07-reentrant"))
                .unwrap();
        }
    });
    theme
        .append_search_path(&fixture.join("k07-first"))
        .unwrap();
    sweep.check(
        "icon theme changed",
        "reentrant edit",
        format!("calls={}", calls.get()),
        table.want("icon theme changed|reentrant edit").to_owned(),
    );
    sweep.check(
        "icon theme changed",
        "path after",
        theme.get_search_path().len().to_string(),
        table.want("icon theme changed|path after").to_owned(),
    );
    sweep.finish();
}
