//! Module: hex_toolkit.tests.verify_hex.h06b.windows
//! Purpose: Prove Window focus and default activation across concrete classes, generic
//! default projection, initial size resolution, titlebar decoration plans and requests, and
//! title synchronization histories, including stale, hidden and destroyed participants.
//! Created: 2026-11-24
//! Architecture: Offscreen Windows own a vertical WidgetBox of real widgets; activation runs
//! through the Window's own focus and default selection, and typed callbacks record which
//! concrete body answered. No native window is realized, so title button requests stay local.

use crate::hex_h06b_support::Log;
use hex_toolkit::box_layout::{BoxMeasurement, BoxOrientation};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::entry::Entry;
use hex_toolkit::header_bar::{
    HeaderBar, HeaderBarDecorationContext, HeaderBarDecorationKind,
    HeaderBarDecorationLayoutSource, HeaderBarError,
};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::switch::Switch;
use hex_toolkit::widget::{Button, ButtonAction, Label, ToggleButton};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{
    Window, WindowChangeKind, WindowControlRequest, WindowDefaultTarget, WindowError,
    WindowTitlebarDecorationError,
};

/// A shown window whose content is a vertical box; returns the window and the box.
fn host() -> (Window, WidgetBox) {
    let window = Window::new();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    window
        .set_child(Some(&OwnedWidget::new(column.clone())))
        .unwrap();
    (window, column)
}

fn add(column: &WidgetBox, object: &OwnedWidget) {
    column.pack_start(object.clone(), false, false, 0).unwrap();
}

#[test]
fn focus_activation_dispatches_each_concrete_class_once_and_respects_eligibility() {
    let (window, column) = host();
    let log = Log::default();
    let button = Button::new("b");
    let toggle = ToggleButton::new("t");
    let check = CheckButton::new("c");
    let radio = RadioButton::new("r");
    let switch = Switch::new();
    let entry = Entry::new("e").unwrap();
    let objects = [
        OwnedWidget::new(button.clone()),
        OwnedWidget::new(toggle.clone()),
        OwnedWidget::new(check.clone()),
        OwnedWidget::new(radio.clone()),
        OwnedWidget::new(switch.clone()),
        OwnedWidget::new(entry.clone()),
    ];
    for object in &objects {
        add(&column, object);
    }
    window.widget().show_all().unwrap();
    for (body, name) in [
        (button.clone(), "button"),
        (toggle.button(), "toggle"),
        (check.button(), "check"),
        (radio.button(), "radio"),
    ] {
        let sink = log.clone();
        body.connect_action(ButtonAction::Activate, move |_| sink.push(name))
            .unwrap();
    }
    let sink = log.clone();
    switch.on_activated(move |_| sink.push("switch"));
    switch.set_animations_enabled(false);
    let sink = log.clone();
    entry.connect_activate(move |_| sink.push("entry"));
    let before = (toggle.is_active(), check.is_active(), switch.is_active());
    for object in &objects {
        window.set_focus(Some(object)).unwrap();
        assert!(window.activate_focus(), "focused activation is accepted");
    }
    assert_eq!(
        log.take(),
        ["button", "toggle", "check", "radio", "switch", "entry"],
        "each concrete body answers its own activation once"
    );
    assert_eq!(
        (toggle.is_active(), check.is_active(), switch.is_active()),
        (before.0, before.1, !before.2),
        "unrealized buttons only emit activate, as GTK; the unanimated switch flips at once"
    );
    window.set_focus(Some(&objects[0])).unwrap();
    button.widget().set_sensitive(false).unwrap();
    assert!(
        !window.activate_focus(),
        "an insensitive focus activates nothing"
    );
    button.widget().set_sensitive(true).unwrap();
    button.widget().set_visible(false).unwrap();
    assert!(
        window.get_focus().is_none() || !window.activate_focus(),
        "a hidden focus is not activated"
    );
    assert!(log.take().is_empty());
    let foreign = OwnedWidget::new(Button::new("x"));
    assert!(
        window.set_focus(Some(&foreign)).is_err(),
        "foreign focus is refused"
    );
    window.set_focus(Some(&objects[5])).unwrap();
    entry.widget().destroy();
    assert!(window.get_focus().is_none(), "a destroyed focus retires");
    assert!(!window.activate_focus());
    window.widget().destroy();
    assert!(!window.activate_focus() && !window.activate_default());
    assert!(matches!(
        window.set_focus(Some(&objects[1])),
        Err(WindowError::Widget(_))
    ));
    assert!(log.take().is_empty());
}

#[test]
fn generic_defaults_keep_non_button_targets_and_legacy_views_report_absence() {
    let (window, column) = host();
    let switch = Switch::new();
    let switch_object = OwnedWidget::new(switch.clone());
    let button = Button::new("ok");
    let button_object = OwnedWidget::new(button.clone());
    add(&column, &switch_object);
    add(&column, &button_object);
    window.widget().show_all().unwrap();
    let kinds = Log::default();
    let sink = kinds.clone();
    window.connect_changed(move |change| {
        if change.kind == WindowChangeKind::DefaultButton {
            sink.push(format!(
                "{}->{}",
                change.before.default_widget.is_some(),
                change.after.default_widget.is_some()
            ));
        }
    });
    assert_eq!(
        window.set_default_widget(Some(&switch_object)),
        Err(WindowError::CannotDefault),
        "can-default is checked first"
    );
    assert!(window.get_default_widget().is_none());
    switch.widget().set_can_default(true).unwrap();
    window.set_default_widget(Some(&switch_object)).unwrap();
    assert!(matches!(
        window.get_default_widget(),
        Some(WindowDefaultTarget::Widget(ref object)) if object.shares_object_with(&switch_object)
    ));
    assert!(
        window.get_default_button().is_none(),
        "a Switch has no Button view"
    );
    switch.widget().set_can_default(false).unwrap();
    assert_eq!(
        window.set_default_widget(Some(&switch_object)),
        Err(WindowError::CannotDefault),
        "an equal target is checked again"
    );
    assert!(
        window.get_default_widget().is_some(),
        "the earlier default stays"
    );
    let activations = Log::default();
    let sink = activations.clone();
    switch.on_activated(move |_| sink.push("switch"));
    switch.set_animations_enabled(false);
    let before = switch.is_active();
    assert!(window.activate_default());
    assert_eq!(
        activations.take(),
        ["switch"],
        "the selected body activates once"
    );
    assert_eq!(switch.is_active(), !before);
    button.widget().set_can_default(true).unwrap();
    window.set_default_button(Some(&button)).unwrap();
    assert!(window.get_default_button().is_some());
    window.set_default_widget(None).unwrap();
    assert!(window.get_default_widget().is_none());
    assert_eq!(
        kinds.take(),
        ["false->true", "true->true", "true->false"],
        "selection, replacement and clearing each commit once"
    );
    window.set_default_widget(None).unwrap();
    assert!(kinds.take().is_empty(), "clearing twice commits nothing");
    window.widget().destroy();
    assert!(window.set_default_widget(Some(&button_object)).is_err());
    assert!(kinds.take().is_empty());
}

#[test]
fn initial_sizes_respect_minimum_requests_and_use_natural_sizes_for_unset_axes() {
    let window = Window::new();
    let requests = BoxMeasurement {
        horizontal: RequestedSize::new(50, 120).unwrap(),
        vertical: RequestedSize::new(30, 60).unwrap(),
    };
    let unset = window.resolve_initial_size(requests).unwrap();
    assert_eq!(
        (unset.width(), unset.height()),
        (120, 60),
        "natural for unset axes"
    );
    window.set_default_size(40, 200).unwrap();
    let sized = window.resolve_initial_size(requests).unwrap();
    assert_eq!(
        (sized.width(), sized.height()),
        (50, 200),
        "a default below the minimum request grows to it"
    );
    window.set_default_size(0, -1).unwrap();
    assert_eq!(
        (window.default_size().width, window.default_size().height),
        (1, -1),
        "zero normalizes to one"
    );
    let tiny = window
        .resolve_initial_size(BoxMeasurement {
            horizontal: RequestedSize::new(0, 0).unwrap(),
            vertical: RequestedSize::new(0, 0).unwrap(),
        })
        .unwrap();
    assert_eq!(
        (tiny.width(), tiny.height()),
        (1, 1),
        "never below one pixel"
    );
    assert_eq!(
        window.set_default_size(-2, 5),
        Err(WindowError::InvalidDefaultSize)
    );
    window.widget().destroy();
    assert!(window.set_default_size(300, 300).is_err(), "terminal");
    let kept = window.resolve_initial_size(requests).unwrap();
    assert_eq!(
        (kept.width(), kept.height()),
        (50, 60),
        "destroyed windows keep their policy"
    );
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

#[test]
fn titlebar_decoration_plans_merge_window_policy_and_request_local_controls() {
    let window = Window::new();
    assert!(matches!(
        window.capture_titlebar_decorations(decoration_context(), None),
        Err(WindowTitlebarDecorationError::Window(
            WindowError::MissingHeaderBar
        ))
    ));
    let bar = HeaderBar::new().unwrap();
    bar.set_show_close_button(true);
    bar.set_decoration_layout(Some("menu:minimize,maximize,close"));
    window
        .set_titlebar(Some(&OwnedWidget::new(bar.clone())))
        .unwrap();
    window.widget().show_all().unwrap();
    let mut context = decoration_context();
    context.resizable = false;
    context.deletable = false;
    let plan = window.capture_titlebar_decorations(context, None).unwrap();
    assert!(
        plan.context().resizable && plan.context().deletable,
        "the window's own policy replaces the caller's observations"
    );
    assert_eq!(
        plan.layout_source(),
        HeaderBarDecorationLayoutSource::Override
    );
    let kinds: Vec<_> = plan.items().iter().map(|item| item.kind).collect();
    assert_eq!(
        kinds,
        [
            HeaderBarDecorationKind::Menu,
            HeaderBarDecorationKind::Minimize,
            HeaderBarDecorationKind::Maximize,
            HeaderBarDecorationKind::Close
        ]
    );
    let requests = Log::default();
    let sink = requests.clone();
    bar.connect_window_request(move |request| {
        sink.push(format!(
            "{:?} toggle={}",
            request.action, request.toggle_maximized
        ))
    });
    assert!(
        bar.widget().is_visible(),
        "show_all reaches the custom titlebar, as gtk_window_forall visits it"
    );
    window.request_titlebar_decoration_action(&plan, 3).unwrap();
    window.request_titlebar_decoration_action(&plan, 2).unwrap();
    assert_eq!(
        requests.take(),
        ["Close toggle=false", "Maximize toggle=true"],
        "requests stay local without a native adapter"
    );
    assert!(matches!(
        window.request_titlebar_decoration_action(&plan, 0),
        Err(WindowTitlebarDecorationError::HeaderBar(
            HeaderBarError::DecorationHasNoWindowAction
        ))
    ));
    assert!(matches!(
        window.request_titlebar_decoration_action(&plan, 9),
        Err(WindowTitlebarDecorationError::HeaderBar(
            HeaderBarError::MissingDecoration
        ))
    ));
    window.set_deletable(false);
    window.set_resizable(false);
    let reduced = window
        .capture_titlebar_decorations(decoration_context(), None)
        .unwrap();
    let kinds: Vec<_> = reduced.items().iter().map(|item| item.kind).collect();
    assert!(
        !kinds.contains(&HeaderBarDecorationKind::Close)
            && !kinds.contains(&HeaderBarDecorationKind::Maximize),
        "non-deletable and non-resizable windows drop close and maximize: {kinds:?}"
    );
    bar.widget().set_visible(false).unwrap();
    assert!(
        window.request_titlebar_decoration_action(&plan, 3).is_err(),
        "a hidden titlebar refuses requests"
    );
    assert!(requests.take().is_empty());
    window.widget().destroy();
    assert!(
        window
            .capture_titlebar_decorations(decoration_context(), None)
            .is_err()
    );
    let _ = WindowControlRequest::Close;
}

#[test]
fn title_sync_keeps_window_and_header_histories_distinct_without_echo() {
    let window = Window::new();
    window.set_title(Some("first")).unwrap();
    let titles = Log::default();
    let sink = titles.clone();
    window.connect_changed(move |change| {
        if change.kind == WindowChangeKind::Title {
            sink.push(format!(
                "window {:?}->{:?}",
                change.before.title.as_deref(),
                change.after.title.as_deref()
            ));
        }
    });
    let bar = HeaderBar::new().unwrap();
    bar.set_title(Some("bar")).unwrap();
    let sink = titles.clone();
    let reader = bar.clone();
    bar.connect_changed(move |change| {
        if change.kind == hex_toolkit::header_bar::HeaderBarChangeKind::Title {
            sink.push(format!("bar -> {:?}", reader.title().as_deref()));
        }
    });
    window
        .set_titlebar(Some(&OwnedWidget::new(bar.clone())))
        .unwrap();
    assert_eq!(
        window.title().as_deref(),
        Some("bar"),
        "admission adopts the bar title"
    );
    assert_eq!(
        titles.take(),
        ["window Some(\"first\")->Some(\"bar\")"],
        "no echo to the bar"
    );
    window.set_title(Some("forward")).unwrap();
    assert_eq!(bar.title().as_deref(), Some("forward"));
    assert_eq!(
        titles.take(),
        [
            "bar -> Some(\"forward\")",
            "window Some(\"bar\")->Some(\"forward\")"
        ],
        "gtk_window_set_title_internal sets the bar title before notifying the window"
    );
    bar.set_title(Some("reverse")).unwrap();
    assert_eq!(window.title().as_deref(), Some("reverse"));
    assert_eq!(
        titles.take(),
        [
            "bar -> Some(\"reverse\")",
            "window Some(\"forward\")->Some(\"reverse\")"
        ],
        "reverse sync reads the bar after its own callbacks"
    );
    window.set_title(None).unwrap();
    assert_eq!(
        bar.title().as_deref(),
        Some(""),
        "None forwards as empty text"
    );
    titles.take();
    let replacement = HeaderBar::new().unwrap();
    replacement.set_title(Some("second bar")).unwrap();
    window
        .set_titlebar(Some(&OwnedWidget::new(replacement.clone())))
        .unwrap();
    assert_eq!(window.title().as_deref(), Some("second bar"));
    titles.take();
    bar.set_title(Some("stale")).unwrap();
    assert_eq!(
        window.title().as_deref(),
        Some("second bar"),
        "the replaced bar no longer drives the title"
    );
    assert_eq!(titles.take(), ["bar -> Some(\"stale\")"]);
    replacement.widget().destroy();
    assert!(
        window.titlebar().is_none(),
        "a destroyed titlebar leaves its slot"
    );
    window.set_title(Some("alone")).unwrap();
    assert_eq!(
        replacement.title().as_deref(),
        Some("second bar"),
        "no forwarding to it"
    );
    window.widget().destroy();
    assert!(window.set_title(Some("late")).is_err());
    let _ = Label::new("");
}

#[test]
fn window_policies_commit_before_callbacks_skip_equal_writes_and_end_at_destroy() {
    let window = Window::new();
    assert!(window.resizable() && window.deletable() && window.accept_focus());
    assert_eq!(
        (window.default_size().width, window.default_size().height),
        (-1, -1)
    );
    let log = Log::default();
    let sink = log.clone();
    let reader = window.clone();
    window.connect_changed(move |change| {
        let (before, after) = (&change.before, &change.after);
        let entry = match change.kind {
            WindowChangeKind::Resizable => {
                format!(
                    "resizable {}->{} now={}",
                    before.resizable,
                    after.resizable,
                    reader.resizable()
                )
            }
            WindowChangeKind::Deletable => format!("deletable {}", after.deletable),
            WindowChangeKind::AcceptFocus => format!("accept-focus {}", after.accept_focus),
            WindowChangeKind::DefaultSize => format!(
                "size {}x{}->{}x{} now={}x{}",
                before.default_size.width,
                before.default_size.height,
                after.default_size.width,
                after.default_size.height,
                reader.default_size().width,
                reader.default_size().height
            ),
            _ => return,
        };
        sink.push(entry);
    });
    window.set_resizable(false);
    window.set_resizable(false);
    window.set_deletable(false);
    window.set_deletable(false);
    window.set_accept_focus(false);
    window.set_accept_focus(false);
    window.set_default_size(200, 0).unwrap();
    window.set_default_width(200).unwrap();
    assert_eq!(
        log.take(),
        [
            "resizable true->false now=false",
            "deletable false",
            "accept-focus false",
            "size -1x-1->200x1 now=200x1"
        ],
        "one committed event per real change, both size axes before the event"
    );
    assert_eq!(
        window.set_default_size(-5, 10),
        Err(WindowError::InvalidDefaultSize)
    );
    assert!(log.take().is_empty(), "a refused size delivers nothing");
    window.widget().destroy();
    log.take();
    window.set_resizable(true);
    window.set_deletable(true);
    window.set_accept_focus(true);
    assert!(window.set_default_size(10, 10).is_err());
    assert!(log.take().is_empty(), "a destroyed window delivers nothing");
    assert_eq!(
        (
            window.resizable(),
            window.deletable(),
            window.accept_focus()
        ),
        (false, false, false),
        "terminal destroy keeps the policies"
    );
    assert_eq!(window.default_size().width, 200);
}
