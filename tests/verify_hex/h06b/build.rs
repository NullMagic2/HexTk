//! Module: hex_toolkit.tests.verify_hex.h06b.build
//! Purpose: Sweep Builder construction of every supported class through malformed property
//! and packing values (refused before publication) and through the object lifecycle: builder
//! drop, caller ownership, destroy keeping the built state, and release of the last handle.
//! Created: 2026-11-24
//! Architecture: Each row is one UI object with id "w" and a check that reads the concrete
//! widget back. Malformed rows load into fresh builders, which must publish nothing and stay
//! usable. Mismatches are collected and reported with the row and step names.

use crate::hex_h06b_support::{get, ui};
use hex_toolkit::builder::{Builder, BuilderCalendarContext};
use hex_toolkit::calendar::{Calendar, CalendarDate};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::drawing_area::DrawingArea;
use hex_toolkit::entry::{Entry, EntryInputPurpose};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::expander::Expander;
use hex_toolkit::fixed::Fixed;
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::level_bar::{LevelBar, LevelBarMode};
use hex_toolkit::link_button::LinkButton;
use hex_toolkit::notebook::Notebook;
use hex_toolkit::overlay::Overlay;
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::search_bar::SearchBar;
use hex_toolkit::spinner::Spinner;
use hex_toolkit::switch::Switch;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::widget::{Button, ButtonRelief, Label, LabelJustification};
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxPack, WidgetBoxPacking};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;

fn context() -> BuilderCalendarContext {
    BuilderCalendarContext {
        date: CalendarDate {
            year: 2024,
            month: 2,
            day: 9,
        },
        week_start: 1,
    }
}

fn builder_for(objects: &str) -> Result<Builder, hex_toolkit::builder::BuilderError> {
    Builder::from_string_with_calendar_context(&ui(objects), context())
}

fn ok(condition: bool, what: &str) -> Result<(), String> {
    if condition {
        Ok(())
    } else {
        Err(what.to_owned())
    }
}

fn of<T: hex_toolkit::widget_object::WidgetObject + Clone>(object: &OwnedWidget) -> T {
    object.downcast_ref::<T>().expect("concrete type").clone()
}

/// Reads the built state back; the flag tells whether the widget was destroyed.
type Check = fn(&OwnedWidget, bool) -> Result<(), String>;

/// Each row's check runs after the builder drops and again after destroy: the caller owns
/// the published body and a destroyed widget keeps its built state.
fn lifecycle_sweep(rows: &[(&str, &str, Check)]) -> Vec<String> {
    let mut failures = Vec::new();
    for (name, xml, check) in rows {
        let builder = match builder_for(xml) {
            Ok(builder) => builder,
            Err(error) => {
                failures.push(format!("{name}: load: {error:?}"));
                continue;
            }
        };
        let widget = builder.get_widget("w").expect("published");
        let weak_builder = builder.downgrade();
        drop(builder);
        if weak_builder.upgrade().is_some() {
            failures.push(format!("{name}: builder outlived its last handle"));
        }
        if let Err(error) = check(&widget, false) {
            failures.push(format!("{name}: after builder drop: {error}"));
        }
        widget.widget_state().destroy();
        if !widget.widget_state().is_destroyed() {
            failures.push(format!("{name}: destroy"));
        }
        if let Err(error) = check(&widget, true) {
            failures.push(format!("{name}: after destroy: {error}"));
        }
        let weak = widget.downgrade();
        drop(widget);
        if weak.upgrade().is_some() {
            failures.push(format!("{name}: the caller's handle was not the last one"));
        }
    }
    failures
}

#[test]
fn built_widgets_stay_caller_owned_and_keep_their_built_state_through_destroy() {
    let rows: Vec<(&str, &str, Check)> = vec![
        (
            "box packing",
            r#"<object class="GtkBox" id="w"><child><object class="GtkLabel" id="a"/><packing><property name="expand">True</property><property name="fill">False</property><property name="padding">3</property><property name="pack-type">end</property></packing></child><child type="center"><object class="GtkLabel" id="c"/></child></object>"#,
            |w, destroyed| {
                let snapshot = of::<WidgetBox>(w).snapshot();
                if destroyed {
                    // gtk_container_destroy destroys and removes every child.
                    return ok(
                        snapshot.children.is_empty(),
                        "children destroyed with the box",
                    );
                }
                ok(snapshot.children.len() == 2, "two children")?;
                ok(
                    snapshot.children[0].packing
                        == WidgetBoxPacking {
                            expand: true,
                            fill: false,
                            padding: 3,
                            pack: WidgetBoxPack::End,
                        },
                    "packing",
                )?;
                ok(
                    snapshot.center == Some(snapshot.children[1].id),
                    "center child",
                )
            },
        ),
        (
            "entry",
            r#"<object class="GtkEntry" id="w"><property name="text">abc</property><property name="max-length">5</property><property name="placeholder-text">hint</property><property name="xalign">0.5</property><property name="has-frame">False</property><property name="progress-fraction">0.25</property><property name="input-purpose">digits</property><property name="caps-lock-warning">False</property><property name="activates-default">True</property><property name="visibility">False</property><property name="invisible-char">35</property></object>"#,
            |w, destroyed| {
                let entry = of::<Entry>(w);
                // Dispose releases the buffer, so a destroyed entry reads empty text, as GTK does
                // (hex2-h06 destroyed probe).
                let text = entry.get_text().ok();
                ok(
                    text.as_deref() == Some(if destroyed { "" } else { "abc" }),
                    "text",
                )?;
                let length = if destroyed { 0 } else { 5 };
                ok(
                    entry.get_max_length().ok() == Some(length),
                    "max-length, from a new buffer",
                )?;
                ok(
                    entry.placeholder_text().as_deref() == Some("hint"),
                    "placeholder",
                )?;
                ok(entry.alignment() == 0.5 && !entry.has_frame(), "display")?;
                ok(entry.get_progress_fraction() == 0.25, "progress")?;
                let policy = entry.input_policy_snapshot();
                ok(policy.purpose == EntryInputPurpose::Digits, "purpose")?;
                ok(!policy.caps_lock_warning, "caps lock")?;
                ok(entry.activates_default(), "activates-default")?;
                ok(
                    !entry.get_visibility() && entry.get_invisible_char() == '#',
                    "mask",
                )
            },
        ),
        (
            "check",
            r#"<object class="GtkCheckButton" id="w"><property name="label">c</property><property name="active">True</property><property name="inconsistent">True</property><property name="draw-indicator">False</property></object>"#,
            |w, _| {
                let check = of::<CheckButton>(w);
                ok(check.is_active(), "active")?;
                ok(check.presentation().inconsistent, "inconsistent")?;
                ok(!check.presentation().draw_indicator, "draw-indicator")
            },
        ),
        (
            "switch",
            r#"<object class="GtkSwitch" id="w"><property name="active">True</property></object>"#,
            |w, _| ok(of::<Switch>(w).is_active(), "active"),
        ),
        (
            "expander",
            r#"<object class="GtkExpander" id="w"><property name="label">x</property><property name="expanded">True</property><property name="spacing">3</property></object>"#,
            |w, destroyed| {
                let expander = of::<Expander>(w);
                let label = (!destroyed).then_some("x");
                ok(
                    expander.label().as_deref() == label,
                    "label body dies with the expander",
                )?;
                ok(expander.expanded() && expander.spacing() == 3, "disclosure")
            },
        ),
        (
            "radio",
            r#"<object class="GtkRadioButton" id="w"><property name="label">r</property><property name="active">True</property></object>"#,
            |w, _| ok(of::<RadioButton>(w).is_active(), "active"),
        ),
        (
            "fixed",
            r#"<object class="GtkFixed" id="w"><property name="border-width">3</property><child><object class="GtkLabel" id="a"/><packing><property name="x">5</property><property name="y">-6</property></packing></child></object>"#,
            |w, destroyed| {
                let fixed = of::<Fixed>(w);
                ok(fixed.border_width() == 3, "border")?;
                if destroyed {
                    return ok(fixed.children().is_empty(), "children destroyed");
                }
                let child = fixed.children().first().cloned().ok_or("child")?;
                let id = fixed.child_id(&child).ok_or("child id")?;
                ok(fixed.child_position(id).ok() == Some((5, -6)), "position")
            },
        ),
        (
            "overlay",
            r#"<object class="GtkOverlay" id="w"><property name="border-width">2</property><child><object class="GtkLabel" id="m"/></child><child type="overlay"><object class="GtkLabel" id="o"/><packing><property name="pass-through">True</property></packing></child></object>"#,
            |w, destroyed| {
                let snapshot = of::<Overlay>(w).snapshot();
                ok(snapshot.border_width == 2, "border")?;
                if destroyed {
                    return ok(snapshot.children.is_empty(), "children destroyed");
                }
                ok(snapshot.main().is_some(), "main child")?;
                ok(
                    snapshot.overlays().len() == 1 && snapshot.overlays()[0].pass_through,
                    "pass-through overlay",
                )
            },
        ),
        (
            "header bar",
            r#"<object class="GtkHeaderBar" id="w"><property name="title">T</property><property name="subtitle">S</property><property name="spacing">4</property><property name="show-close-button">True</property><property name="decoration-layout">menu:close</property><child><object class="GtkButton" id="b"/><packing><property name="pack-type">end</property></packing></child></object>"#,
            |w, _| {
                let bar = of::<HeaderBar>(w);
                ok(bar.title().as_deref() == Some("T"), "title")?;
                ok(bar.spacing() == 4 && bar.show_close_button(), "policy")?;
                ok(
                    bar.decoration_layout().as_deref() == Some("menu:close"),
                    "decoration",
                )
            },
        ),
        (
            "notebook",
            r#"<object class="GtkNotebook" id="w"><property name="show-tabs">False</property><child><object class="GtkLabel" id="p1"/><packing><property name="tab-expand">True</property></packing></child><child type="tab"><object class="GtkLabel" id="t1"><property name="label">One</property></object></child></object>"#,
            |w, destroyed| {
                let notebook = of::<Notebook>(w);
                ok(!notebook.show_tabs(), "show-tabs")?;
                if destroyed {
                    return ok(notebook.n_pages() == 0, "pages destroyed");
                }
                ok(notebook.n_pages() == 1, "pages")?;
                let page = notebook.nth_page(0).ok_or("page")?;
                ok(page.tab_expand, "tab-expand")?;
                ok(
                    notebook.tab_label_text(page.id).ok().flatten().as_deref() == Some("One"),
                    "typed tab label",
                )
            },
        ),
        (
            "label",
            r#"<object class="GtkLabel" id="w"><property name="label">_Hi</property><property name="use-underline">True</property><property name="justify">right</property><property name="ellipsize">middle</property><property name="width-chars">4</property><property name="max-width-chars">9</property><property name="single-line-mode">True</property><property name="selectable">True</property><property name="no-show-all">True</property></object>"#,
            |w, _| {
                let label = of::<Label>(w);
                ok(label.text() == "Hi", "display text")?;
                ok(label.justify() == LabelJustification::Right, "justify")?;
                ok(label.ellipsize() == TextEllipsizeMode::Middle, "ellipsize")?;
                ok(
                    (label.width_chars(), label.max_width_chars()) == (4, 9),
                    "widths",
                )?;
                ok(label.single_line_mode() && label.selectable(), "policies")?;
                ok(w.widget_state().no_show_all(), "no-show-all")
            },
        ),
        (
            "button",
            r#"<object class="GtkButton" id="w"><property name="label">_Go</property><property name="use-underline">True</property><property name="xalign">0.25</property><property name="relief">none</property><property name="focus-on-click">False</property><property name="can-default">True</property><property name="receives-default">False</property></object>"#,
            |w, destroyed| {
                let button = of::<Button>(w);
                ok(button.use_underline() && button.xalign() == 0.25, "caption")?;
                // Destroyed row: relief reads the flat class of the style context, which retires
                // at destroy, so the getter falls back to Normal (GTK keeps NONE).
                let relief = if destroyed {
                    ButtonRelief::Normal
                } else {
                    ButtonRelief::None
                };
                ok(button.relief() == relief, "relief")?;
                let base = w.widget_state();
                ok(!base.focus_on_click(), "focus-on-click")?;
                ok(
                    base.can_default() && !base.receives_default(),
                    "default selectors",
                )
            },
        ),
        (
            "window",
            r#"<object class="GtkWindow" id="w"><property name="title">Main</property><property name="default-width">300</property><property name="default-height">0</property><property name="resizable">False</property><property name="deletable">False</property><property name="accept-focus">False</property><child><object class="GtkLabel" id="c"/></child><child type="titlebar"><object class="GtkHeaderBar" id="t"/></child></object>"#,
            |w, destroyed| {
                let window = of::<Window>(w);
                // Admitting the header bar adopts its null title after the title property, as
                // gtk_window_set_titlebar runs on_titlebar_title_notify.
                ok(window.title().is_none(), "title adopted from the titlebar")?;
                let size = window.default_size();
                ok(
                    (size.width, size.height) == (300, 1),
                    "default size; zero becomes one",
                )?;
                ok(
                    !window.resizable() && !window.deletable() && !window.accept_focus(),
                    "policy",
                )?;
                let slots = window.child().is_some() && window.titlebar().is_some();
                ok(slots != destroyed, "slots, emptied by destroy")
            },
        ),
        (
            "level bar",
            r#"<object class="GtkLevelBar" id="w"><property name="max-value">4</property><property name="value">2</property><property name="mode">discrete</property><offsets><offset name="mid" value="1.5"/></offsets></object>"#,
            |w, _| {
                let bar = of::<LevelBar>(w);
                ok(
                    bar.value() == 2.0 && bar.mode() == LevelBarMode::Discrete,
                    "value",
                )?;
                ok(bar.get_offset_value(Some("mid")) == Some(1.5), "offset")
            },
        ),
        (
            "spinner",
            r#"<object class="GtkSpinner" id="w"><property name="active">True</property></object>"#,
            |w, _| ok(of::<Spinner>(w).active_property(), "active"),
        ),
        (
            "event box",
            r#"<object class="GtkEventBox" id="w"><property name="visible-window">False</property><property name="above-child">True</property><child><object class="GtkLabel" id="c"/></child></object>"#,
            |w, _| {
                let event_box = of::<EventBox>(w);
                ok(
                    !event_box.visible_window() && event_box.above_child(),
                    "policies",
                )
            },
        ),
        (
            "drawing area",
            r#"<object class="GtkDrawingArea" id="w"><property name="width-request">7</property><property name="height-request">5</property><property name="sensitive">False</property></object>"#,
            |w, _| {
                ok(w.downcast_ref::<DrawingArea>().is_some(), "concrete")?;
                ok(!w.widget_state().is_sensitive(), "sensitive")
            },
        ),
        (
            "link button",
            r#"<object class="GtkLinkButton" id="w"><property name="uri">https://example.invalid/</property><property name="visited">True</property><property name="label">L</property></object>"#,
            |w, _| {
                let link = of::<LinkButton>(w);
                ok(&*link.get_uri() == "https://example.invalid/", "uri")?;
                ok(link.get_visited(), "visited")
            },
        ),
        (
            "search bar",
            r#"<object class="GtkSearchBar" id="w"><property name="search-mode-enabled">True</property><property name="show-close-button">True</property><child><object class="GtkEntry" id="e"/></child></object>"#,
            |w, destroyed| {
                let bar = of::<SearchBar>(w);
                // Destroyed row: the close button child dies with the bar (GTK reads it hidden
                // too), and HexTk's mode reads off where GTK keeps TRUE (hex2-h06 destroyed probe).
                ok(bar.search_mode() != destroyed, "search mode")?;
                ok(bar.show_close_button() != destroyed, "close button")
            },
        ),
        (
            "calendar",
            r#"<object class="GtkCalendar" id="w"><property name="month">5</property><property name="day">20</property></object>"#,
            |w, _| {
                let date = of::<Calendar>(w).date();
                ok(
                    (date.year, date.month, date.day) == (2024, 5, 20),
                    "date over the context",
                )
            },
        ),
    ];
    let failures = lifecycle_sweep(&rows);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn malformed_values_refuse_whole_additions_and_leave_the_builder_usable() {
    let rows = [
        (
            "box pack-type",
            r#"<object class="GtkBox" id="w"><child><object class="GtkLabel"/><packing><property name="pack-type">middle</property></packing></child></object>"#,
        ),
        (
            "box padding",
            r#"<object class="GtkBox" id="w"><child><object class="GtkLabel"/><packing><property name="padding">-1</property></packing></child></object>"#,
        ),
        (
            "box padding range",
            r#"<object class="GtkBox" id="w"><child><object class="GtkLabel"/><packing><property name="padding">70000</property></packing></child></object>"#,
        ),
        (
            "box expand",
            r#"<object class="GtkBox" id="w"><child><object class="GtkLabel"/><packing><property name="expand">maybe</property></packing></child></object>"#,
        ),
        (
            "box unknown child type",
            r#"<object class="GtkBox" id="w"><child type="side"><object class="GtkLabel"/></child></object>"#,
        ),
        (
            "entry max-length",
            r#"<object class="GtkEntry" id="w"><property name="max-length">70000</property></object>"#,
        ),
        (
            "entry xalign",
            r#"<object class="GtkEntry" id="w"><property name="xalign">1.5</property></object>"#,
        ),
        (
            "entry purpose",
            r#"<object class="GtkEntry" id="w"><property name="input-purpose">sideways</property></object>"#,
        ),
        (
            "entry progress",
            r#"<object class="GtkEntry" id="w"><property name="progress-fraction">nan</property></object>"#,
        ),
        (
            "entry caps",
            r#"<object class="GtkEntry" id="w"><property name="caps-lock-warning">maybe</property></object>"#,
        ),
        (
            "entry default",
            r#"<object class="GtkEntry" id="w"><property name="activates-default">2</property></object>"#,
        ),
        (
            "entry visibility",
            r#"<object class="GtkEntry" id="w"><property name="visibility">perhaps</property></object>"#,
        ),
        (
            "check active",
            r#"<object class="GtkCheckButton" id="w"><property name="active">maybe</property></object>"#,
        ),
        (
            "check inconsistent",
            r#"<object class="GtkCheckButton" id="w"><property name="inconsistent">2</property></object>"#,
        ),
        (
            "switch active",
            r#"<object class="GtkSwitch" id="w"><property name="active">yes please</property></object>"#,
        ),
        (
            "expander spacing",
            r#"<object class="GtkExpander" id="w"><property name="spacing">-1</property></object>"#,
        ),
        (
            "expander expanded",
            r#"<object class="GtkExpander" id="w"><property name="expanded">open</property></object>"#,
        ),
        (
            "radio active",
            r#"<object class="GtkRadioButton" id="w"><property name="active">maybe</property></object>"#,
        ),
        (
            "radio group target",
            r#"<object class="GtkRadioButton" id="w"><property name="group">absent</property></object>"#,
        ),
        (
            "fixed border",
            r#"<object class="GtkFixed" id="w"><property name="border-width">70000</property></object>"#,
        ),
        (
            "fixed x",
            r#"<object class="GtkFixed" id="w"><child><object class="GtkLabel"/><packing><property name="x">left</property></packing></child></object>"#,
        ),
        (
            "overlay index",
            r#"<object class="GtkOverlay" id="w"><child type="overlay"><object class="GtkLabel"/><packing><property name="index">top</property></packing></child></object>"#,
        ),
        (
            "overlay pass-through",
            r#"<object class="GtkOverlay" id="w"><child type="overlay"><object class="GtkLabel"/><packing><property name="pass-through">maybe</property></packing></child></object>"#,
        ),
        (
            "header spacing",
            r#"<object class="GtkHeaderBar" id="w"><property name="spacing">-3</property></object>"#,
        ),
        (
            "header close",
            r#"<object class="GtkHeaderBar" id="w"><property name="show-close-button">x</property></object>"#,
        ),
        (
            "header pack-type",
            r#"<object class="GtkHeaderBar" id="w"><child><object class="GtkLabel"/><packing><property name="pack-type">middle</property></packing></child></object>"#,
        ),
        (
            "header layout-set",
            r#"<object class="GtkHeaderBar" id="w"><property name="decoration-layout-set">x</property></object>"#,
        ),
        (
            "notebook position",
            r#"<object class="GtkNotebook" id="w"><child><object class="GtkLabel"/><packing><property name="position">first</property></packing></child></object>"#,
        ),
        (
            "notebook tab-expand",
            r#"<object class="GtkNotebook" id="w"><child><object class="GtkLabel"/><packing><property name="tab-expand">maybe</property></packing></child></object>"#,
        ),
        (
            "no-show-all",
            r#"<object class="GtkLabel" id="w"><property name="no-show-all">maybe</property></object>"#,
        ),
        (
            "button xalign",
            r#"<object class="GtkButton" id="w"><property name="xalign">2</property></object>"#,
        ),
        (
            "button relief",
            r#"<object class="GtkButton" id="w"><property name="relief">raised</property></object>"#,
        ),
        (
            "focus-on-click",
            r#"<object class="GtkButton" id="w"><property name="focus-on-click">maybe</property></object>"#,
        ),
        (
            "use-underline",
            r#"<object class="GtkButton" id="w"><property name="use-underline">maybe</property></object>"#,
        ),
        (
            "can-default",
            r#"<object class="GtkButton" id="w"><property name="can-default">maybe</property></object>"#,
        ),
        (
            "receives-default",
            r#"<object class="GtkButton" id="w"><property name="receives-default">x</property></object>"#,
        ),
        (
            "window resizable",
            r#"<object class="GtkWindow" id="w"><property name="resizable">maybe</property></object>"#,
        ),
        (
            "window deletable",
            r#"<object class="GtkWindow" id="w"><property name="deletable">2</property></object>"#,
        ),
        (
            "window accept-focus",
            r#"<object class="GtkWindow" id="w"><property name="accept-focus">x</property></object>"#,
        ),
        (
            "window default-width",
            r#"<object class="GtkWindow" id="w"><property name="default-width">-2</property></object>"#,
        ),
        (
            "window two titlebars",
            r#"<object class="GtkWindow" id="w"><child type="titlebar"><object class="GtkHeaderBar"/></child><child type="titlebar"><object class="GtkHeaderBar"/></child></object>"#,
        ),
        (
            "label single-line",
            r#"<object class="GtkLabel" id="w"><property name="single-line-mode">x</property></object>"#,
        ),
        (
            "label selectable",
            r#"<object class="GtkLabel" id="w"><property name="selectable">maybe</property></object>"#,
        ),
        (
            "label justify",
            r#"<object class="GtkLabel" id="w"><property name="justify">sideways</property></object>"#,
        ),
        (
            "label width",
            r#"<object class="GtkLabel" id="w"><property name="width-chars">-2</property></object>"#,
        ),
        (
            "label ellipsize",
            r#"<object class="GtkLabel" id="w"><property name="ellipsize">PANGO_ELLIPSIZE_NOWHERE</property></object>"#,
        ),
        (
            "link visited",
            r#"<object class="GtkLinkButton" id="w"><property name="visited">maybe</property></object>"#,
        ),
        (
            "level mode",
            r#"<object class="GtkLevelBar" id="w"><property name="mode">sideways</property></object>"#,
        ),
        (
            "level offset",
            r#"<object class="GtkLevelBar" id="w"><offsets><offset name="x" value="many"/></offsets></object>"#,
        ),
        (
            "spinner active",
            r#"<object class="GtkSpinner" id="w"><property name="active">spin</property></object>"#,
        ),
        (
            "event box",
            r#"<object class="GtkEventBox" id="w"><property name="above-child">maybe</property></object>"#,
        ),
        (
            "search mode",
            r#"<object class="GtkSearchBar" id="w"><property name="search-mode-enabled">maybe</property></object>"#,
        ),
        (
            "calendar month",
            r#"<object class="GtkCalendar" id="w"><property name="month">12</property></object>"#,
        ),
        (
            "calendar day",
            r#"<object class="GtkCalendar" id="w"><property name="day">32</property></object>"#,
        ),
    ];
    let mut failures = Vec::new();
    for (name, xml) in rows {
        let builder = Builder::new_with_calendar_context(context());
        let prefix = r#"<object class="GtkLabel" id="first"/>"#;
        match builder.add_from_string(&ui(&format!("{prefix}{xml}"))) {
            Ok(()) => failures.push(format!("{name}: accepted")),
            Err(_) => {
                if !builder.get_objects().is_empty() {
                    failures.push(format!("{name}: published part of a refused addition"));
                }
            }
        }
        if builder
            .add_from_string(&ui(r#"<object class="GtkLabel" id="after"/>"#))
            .is_err()
            || builder.get_widget("after").is_none()
        {
            failures.push(format!("{name}: the builder stays usable"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    let _ = get::<Label>;
}
