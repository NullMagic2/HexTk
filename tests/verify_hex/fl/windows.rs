//! Module: hex_toolkit.tests.verify_hex.fl.windows
//! Purpose: Prove Window reported activation gates and summaries, Entry containing-Window
//! summaries, titlebar control plans checked against the Window, and title-forwarding ordinals
//! with their completion watermark and exhaustion.
//! Created: 2026-12-02
//! Architecture: Offscreen Windows own a vertical WidgetBox of real Buttons and Entries; Button
//! activate handlers recurse, unwind, remove or disable their own Button mid-activation. HeaderBar
//! titlebars forward titles both ways. No native window is realized.

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::entry::{Entry, EntryWindowActivationCondition};
use hex_toolkit::header_bar::{HeaderBar, HeaderBarDecorationContext, HeaderBarDecorationKind};
use hex_toolkit::widget::{Button, ButtonAction};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{
    Window, WindowActivationKind, WindowDefaultInterruption, WindowDefaultSelection,
    WindowTitleDirection, WindowTitlebarDecorationError, WindowTitlebarStaleness,
};
use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

const DEFAULT: WindowActivationKind = WindowActivationKind::Default;

fn host() -> (Window, WidgetBox) {
    let window = Window::new();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    window
        .set_child(Some(&OwnedWidget::new(column.clone())))
        .unwrap();
    (window, column)
}

/// A Button whose widget name is its label, so reports can be matched by name.
fn named(label: &str) -> Button {
    let button = Button::new(label);
    button.widget().set_name(Some(label)).unwrap();
    button
}

fn name_of(target: &hex_toolkit::widget::WidgetState) -> Option<String> {
    target.name().map(|name| name.to_string())
}

/// A shown window with a default Button; returns the window, its box, the button and clicks.
fn default_host() -> (Window, WidgetBox, Button, Rc<Cell<u32>>) {
    let (window, column) = host();
    let button = named("ok");
    column
        .pack_start(OwnedWidget::new(button.clone()), false, false, 0)
        .unwrap();
    button.widget().set_can_default(true).unwrap();
    window.set_default_button(Some(&button)).unwrap();
    window.widget().show_all().unwrap();
    let clicks = Rc::new(Cell::new(0));
    let counter = clicks.clone();
    button
        .connect_action(ButtonAction::Activate, move |_| {
            counter.set(counter.get() + 1)
        })
        .unwrap();
    (window, column, button, clicks)
}

#[test]
fn reported_activation_keeps_the_selected_unit_and_exact_click_attempts() {
    let (window, column, _button, clicks) = default_host();
    let report = window.activate_reported(DEFAULT);
    let summary = report.summary;
    assert_eq!(summary.kind, DEFAULT);
    assert_eq!(summary.selection, WindowDefaultSelection::Default);
    assert_eq!((summary.attempts, summary.accepted), (1, true));
    assert_eq!((summary.interrupted, summary.stale), (None, None));
    assert_eq!(name_of(&report.target.unwrap()).as_deref(), Some("ok"));
    assert_eq!(clicks.get(), 1);

    let other = named("focus");
    column
        .pack_start(OwnedWidget::new(other.clone()), false, false, 0)
        .unwrap();
    other.widget().show_all().unwrap();
    window
        .set_focus(Some(&OwnedWidget::new(other.clone())))
        .unwrap();
    let focus = window.activate_reported(WindowActivationKind::Focus);
    assert_eq!(focus.summary.selection, WindowDefaultSelection::Focus);
    assert_eq!(name_of(&focus.target.unwrap()).as_deref(), Some("focus"));
    window.set_default_button(None).unwrap();
    window.set_focus(None).unwrap();
    let nothing = window.activate_reported(DEFAULT);
    assert_eq!(nothing.summary.selection, WindowDefaultSelection::Nothing);
    assert_eq!(nothing.summary.attempts, 0);
    assert!(nothing.target.is_none() && !nothing.summary.accepted);
    assert_eq!(
        clicks.get(),
        1,
        "only the first activation clicked the default"
    );
}

#[test]
fn recursive_and_unwound_activations_close_the_gate_and_stale_targets_are_reported() {
    let (window, column, button, clicks) = default_host();
    let nested = Rc::new(RefCell::new(None));
    let (sink, reentrant) = (nested.clone(), window.clone());
    let handler = button
        .connect_action(ButtonAction::Activate, move |_| {
            sink.replace(Some(reentrant.activate_reported(DEFAULT).summary));
        })
        .unwrap();
    let outer = window.activate_reported(DEFAULT);
    let inner = nested.take().expect("the click handler activated again");
    assert_eq!(
        inner.interrupted,
        Some(WindowDefaultInterruption::Recursive)
    );
    assert_eq!(inner.attempts, 0);
    assert_eq!((outer.summary.attempts, outer.summary.accepted), (1, true));
    assert_eq!(
        clicks.get(),
        1,
        "the recursive default made no click attempt"
    );
    assert!(button.disconnect_action(handler));

    let disabler = button.clone();
    let handler = button
        .connect_action(ButtonAction::Activate, move |_| {
            disabler.widget().set_sensitive(false).unwrap()
        })
        .unwrap();
    let report = window.activate_reported(DEFAULT);
    assert_eq!(report.summary.attempts, 1);
    assert_eq!(
        report.summary.stale,
        Some(WindowDefaultInterruption::Ineligible)
    );
    assert_eq!(
        name_of(report.target.as_ref().unwrap()).as_deref(),
        Some("ok")
    );
    button.disconnect_action(handler);
    button.widget().set_sensitive(true).unwrap();

    let remover = column.clone();
    let mover = named("moving");
    let moving_id = column
        .pack_start(OwnedWidget::new(mover.clone()), false, false, 0)
        .unwrap();
    mover.widget().set_can_default(true).unwrap();
    mover.widget().show_all().unwrap();
    window.set_default_button(Some(&mover)).unwrap();
    mover
        .connect_action(ButtonAction::Activate, move |_| {
            remover.remove(moving_id).unwrap()
        })
        .unwrap();
    let report = window.activate_reported(DEFAULT);
    assert_eq!(
        (report.summary.attempts, report.summary.accepted),
        (1, true)
    );
    assert_eq!(
        report.summary.stale,
        Some(WindowDefaultInterruption::Ancestry)
    );
    assert_eq!(name_of(&report.target.unwrap()).as_deref(), Some("moving"));

    window.set_default_button(Some(&button)).unwrap();
    let handler = button
        .connect_action(ButtonAction::Activate, |_| {
            panic!("fin-last: handler unwinds through activation")
        })
        .unwrap();
    let unwound = catch_unwind(AssertUnwindSafe(|| window.activate_reported(DEFAULT)));
    assert!(unwound.is_err());
    button.disconnect_action(handler);
    let before = clicks.get();
    let refused = window.activate_reported(DEFAULT);
    assert_eq!(
        refused.summary.interrupted,
        Some(WindowDefaultInterruption::Panicked)
    );
    assert_eq!(refused.summary.attempts, 0);
    assert!(refused.target.is_none());
    assert_eq!(
        clicks.get(),
        before,
        "the closed gate made no click attempt"
    );
}

#[test]
fn activation_summaries_are_copied_once_and_destroyed_windows_refuse() {
    let (window, _column, button, clicks) = default_host();
    let report = window.activate_reported(DEFAULT);
    let copy = report.summary;
    button.widget().destroy();
    assert_eq!(report.summary, copy, "the summary holds no live widget");
    assert!(
        report.target.as_ref().unwrap().is_destroyed(),
        "the full report keeps the unit"
    );

    let (window, _column, button, _) = default_host();
    let closer = window.clone();
    button
        .connect_action(ButtonAction::Activate, move |_| closer.widget().destroy())
        .unwrap();
    let report = window.activate_reported(DEFAULT);
    assert_eq!(report.summary.attempts, 1);
    assert_eq!(
        report.summary.stale,
        Some(WindowDefaultInterruption::Destroyed)
    );
    let after = window.activate_reported(DEFAULT);
    assert_eq!(
        after.summary.interrupted,
        Some(WindowDefaultInterruption::Destroyed)
    );
    assert_eq!(after.summary.attempts, 0);
    assert!(clicks.get() <= 1);
}

#[test]
fn entry_summaries_copy_the_containing_window_history_and_conditions() {
    let (window, column, _button, clicks) = default_host();
    let entry = Entry::new("text").unwrap();
    column
        .pack_start(OwnedWidget::new(entry.clone()), false, false, 0)
        .unwrap();
    entry.widget().show_all().unwrap();
    entry.set_activates_default(true);
    let activation = entry.activate_containing_window().unwrap().unwrap();
    assert_eq!(
        activation.condition,
        EntryWindowActivationCondition::Admitted
    );
    assert_eq!(activation.activated, Some(true));
    let report = activation
        .report
        .as_ref()
        .expect("the Window's full report");
    assert_eq!(activation.summary.condition, activation.condition);
    assert_eq!(activation.summary.window, Some(report.summary));
    assert_eq!(report.summary.selection, WindowDefaultSelection::Default);
    assert_eq!(report.summary.attempts, 1);
    assert_eq!(
        name_of(report.target.as_ref().unwrap()).as_deref(),
        Some("ok")
    );
    assert_eq!(clicks.get(), 1);
    let kept = activation.summary;
    window.widget().destroy();
    assert_eq!(
        activation.summary, kept,
        "the summary was copied when activation completed"
    );

    let (window, column, button, clicks) = default_host();
    let entry = Entry::new("focus").unwrap();
    column
        .pack_start(OwnedWidget::new(entry.clone()), false, false, 0)
        .unwrap();
    entry.widget().show_all().unwrap();
    entry.set_activates_default(true);
    window
        .set_focus(Some(&OwnedWidget::new(entry.clone())))
        .unwrap();
    button.widget().set_sensitive(false).unwrap();
    let refused = entry.activate_containing_window().unwrap().unwrap();
    assert_eq!(
        refused.condition,
        EntryWindowActivationCondition::FocusedWithoutSensitiveDefault
    );
    assert!(refused.report.is_none() && refused.activated.is_none());
    assert_eq!(refused.summary.window, None);
    assert_eq!(clicks.get(), 0);
    let lone = Entry::new("alone").unwrap();
    assert!(lone.activate_containing_window().unwrap().is_none());
    lone.widget().destroy();
    assert!(lone.activate_containing_window().is_err());
}

fn decoration_context() -> HeaderBarDecorationContext {
    HeaderBarDecorationContext {
        is_toplevel: true,
        sovereign: true,
        resizable: true,
        deletable: true,
        maximized: false,
        window_icon_available: true,
        application_menu_available: true,
        shell_shows_application_menu: false,
    }
}

fn titled() -> (Window, HeaderBar, Rc<RefCell<Vec<String>>>) {
    let window = Window::new();
    let bar = HeaderBar::new().unwrap();
    bar.set_show_close_button(true);
    bar.set_decoration_layout(Some("menu:minimize,close"));
    window
        .set_titlebar(Some(&OwnedWidget::new(bar.clone())))
        .unwrap();
    window.widget().show_all().unwrap();
    let requests = Rc::new(RefCell::new(Vec::new()));
    let sink = requests.clone();
    bar.connect_window_request(move |request| {
        sink.borrow_mut().push(format!("{:?}", request.action))
    });
    (window, bar, requests)
}

fn kinds(plan: &hex_toolkit::window::WindowTitlebarControlPlan) -> Vec<HeaderBarDecorationKind> {
    plan.controls()
        .items()
        .iter()
        .map(|item| item.kind)
        .collect()
}

#[test]
fn titlebar_control_plans_refuse_owner_titlebar_transient_and_revision_changes() {
    let (window, bar, requests) = titled();
    let plan = window
        .capture_titlebar_controls(decoration_context(), None)
        .unwrap();
    assert_eq!(plan.revision(), window.revision());
    let desired = vec![
        HeaderBarDecorationKind::Menu,
        HeaderBarDecorationKind::Minimize,
        HeaderBarDecorationKind::Close,
    ];
    assert_eq!(kinds(&plan), desired);
    window.request_titlebar_control(&plan, 2).unwrap();
    assert_eq!(
        requests.borrow_mut().drain(..).collect::<Vec<_>>(),
        ["Close"]
    );

    let stale = |plan, expected| {
        assert!(matches!(
            window.request_titlebar_control(plan, 2),
            Err(WindowTitlebarDecorationError::Stale(reason)) if reason == expected
        ));
    };
    let before = window.revision();
    window.set_title(Some("moved on")).unwrap();
    assert!(window.revision() > before);
    stale(&plan, WindowTitlebarStaleness::Revision);
    assert_eq!(kinds(&plan), desired, "the desired controls stay readable");

    let fresh = window
        .capture_titlebar_controls(decoration_context(), None)
        .unwrap();
    let parent = Window::new();
    window.set_transient_for(Some(&parent)).unwrap();
    stale(&fresh, WindowTitlebarStaleness::Transient);
    let parented = window
        .capture_titlebar_controls(decoration_context(), None)
        .unwrap();
    let grandparent = Window::new();
    parent.set_transient_for(Some(&grandparent)).unwrap();
    stale(&parented, WindowTitlebarStaleness::Transient);

    let current = window
        .capture_titlebar_controls(decoration_context(), None)
        .unwrap();
    let replacement = HeaderBar::new().unwrap();
    window
        .set_titlebar(Some(&OwnedWidget::new(replacement.clone())))
        .unwrap();
    stale(&current, WindowTitlebarStaleness::Titlebar);
    let (other, _, _) = titled();
    let foreign = other
        .capture_titlebar_controls(decoration_context(), None)
        .unwrap();
    stale(&foreign, WindowTitlebarStaleness::Owner);
    assert!(
        requests.borrow().is_empty(),
        "no stale plan reached the bar"
    );
    drop(bar);
}

#[test]
fn titlebar_control_plans_outlive_their_window_and_refuse_after_destroy() {
    let (window, _bar, requests) = titled();
    let plan = window
        .capture_titlebar_controls(decoration_context(), None)
        .unwrap();
    window.widget().destroy();
    assert!(matches!(
        window.request_titlebar_control(&plan, 2),
        Err(WindowTitlebarDecorationError::Stale(
            WindowTitlebarStaleness::Owner
        ))
    ));
    assert_eq!(plan.controls().items().len(), 3);
    assert!(
        window
            .capture_titlebar_controls(decoration_context(), None)
            .is_err()
    );
    let (window, _bar, _) = titled();
    let orphan = window
        .capture_titlebar_controls(decoration_context(), None)
        .unwrap();
    let survivor = Window::new();
    drop(window);
    assert!(matches!(
        survivor.request_titlebar_control(&orphan, 2),
        Err(WindowTitlebarDecorationError::Stale(
            WindowTitlebarStaleness::Owner
        ))
    ));
    assert!(requests.borrow().is_empty());
}

#[test]
fn nested_title_forwarding_wins_over_the_outer_one_and_ordinals_stop_at_exhaustion() {
    let (window, bar, _) = titled();
    let installed = window.title_forwarding_watermark();
    assert_eq!(installed, 1, "installing the bar forwarded its title once");
    window.set_title(Some("A")).unwrap();
    let last = window.last_title_forwarding().expect("forwarded");
    assert_eq!(last.direction, WindowTitleDirection::FromTitlebar);
    assert_eq!(
        last.ordinal, 3,
        "the nested echo took ordinal 3 inside outer ordinal 2"
    );
    assert_eq!(last.title.as_deref(), Some("A"));
    assert!(last.accepted);
    assert_eq!(window.title_forwarding_watermark(), 3);
    bar.set_title(Some("B")).unwrap();
    let last = window.last_title_forwarding().unwrap();
    assert_eq!(
        (last.ordinal, last.direction),
        (4, WindowTitleDirection::FromTitlebar)
    );
    assert_eq!(window.title().as_deref(), Some("B"));
    assert!(window.set_title(Some("bad\0title")).is_err());
    assert_eq!(
        window.title_forwarding_watermark(),
        4,
        "a refused title forwards nothing"
    );

    assert!(
        !window.continue_title_ordinals(1),
        "the sequence never moves back"
    );
    assert!(window.continue_title_ordinals(u64::MAX - 1));
    window.set_title(Some("C")).unwrap();
    let last = window.last_title_forwarding().unwrap();
    assert_eq!(last.ordinal, u64::MAX);
    assert_eq!(last.direction, WindowTitleDirection::ToTitlebar);
    assert_eq!(last.title.as_deref(), Some("C"));
    assert!(
        window.title_ordinals_exhausted(),
        "the nested echo found no ordinal left"
    );
    assert_eq!(window.title_forwarding_watermark(), u64::MAX);
    assert_eq!(bar.title().as_deref(), Some("C"));
    bar.set_title(Some("D")).unwrap();
    assert_eq!(
        window.title().as_deref(),
        Some("C"),
        "forwarding stopped for good"
    );
    window.set_title(Some("E")).unwrap();
    assert_eq!(bar.title().as_deref(), Some("D"));
    assert_eq!(window.last_title_forwarding().unwrap().ordinal, u64::MAX);
}

#[test]
fn removed_and_destroyed_titlebars_stop_forwarding_and_keep_the_last_outcome() {
    let (window, bar, _) = titled();
    window.set_title(Some("one")).unwrap();
    let kept = window.last_title_forwarding().unwrap();
    window.set_titlebar(None).unwrap();
    bar.set_title(Some("detached")).unwrap();
    assert_eq!(window.title().as_deref(), Some("one"));
    assert_eq!(window.last_title_forwarding(), Some(kept.clone()));
    window.set_title(Some("two")).unwrap();
    assert_eq!(window.last_title_forwarding(), Some(kept.clone()));
    window.widget().destroy();
    assert!(window.set_title(Some("three")).is_err());
    assert_eq!(window.last_title_forwarding(), Some(kept));
    let fresh = Window::new();
    assert!(fresh.last_title_forwarding().is_none());
    assert_eq!(fresh.title_forwarding_watermark(), 0);
}
