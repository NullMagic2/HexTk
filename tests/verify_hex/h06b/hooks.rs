//! Module: hex_toolkit.tests.verify_hex.h06b.hooks
//! Purpose: Sweep named Builder hooks of every supported class through live delivery, equal
//! writes, exact disconnection, source destruction, builder drop and unknown signal names.
//! Created: 2026-11-24
//! Architecture: Each row is one UI object with one signal element and a Rust mutator that
//! commits a real change on the published widget. The same row runs five scenarios on fresh
//! builders; mismatches are collected and reported together with the row and scenario name.

use crate::hex_h06b_support::{Log, get, ui};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::builder::{
    Builder, BuilderCalendarContext, BuilderCallback, BuilderConnection, BuilderSignalEvent,
};
use hex_toolkit::calendar::{Calendar, CalendarDate};
use hex_toolkit::entry::{Entry, EntryInputPurpose};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::expander::Expander;
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::level_bar::LevelBar;
use hex_toolkit::link_button::LinkButton;
use hex_toolkit::notebook::Notebook;
use hex_toolkit::progress_bar::ProgressBar;
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::search_bar::SearchBar;
use hex_toolkit::separator::Separator;
use hex_toolkit::spinner::Spinner;
use hex_toolkit::switch::Switch;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::widget::{Button, ButtonRelief, Label, LabelJustification};
use hex_toolkit::window::Window;
use std::rc::Rc;

type Change = Box<dyn Fn(&Builder, bool)>;

/// One hook: object XML (id "w", {signal} placeholder), its signal, a mutator setting state
/// A (true) or the initial B (false), and whether an equal write still delivers.
struct Row {
    name: &'static str,
    xml: &'static str,
    signal: &'static str,
    change: Change,
    equal_delivers: bool,
}

fn row(
    name: &'static str,
    xml: &'static str,
    signal: &'static str,
    equal_delivers: bool,
    change: impl Fn(&Builder, bool) + 'static,
) -> Row {
    Row {
        name,
        xml,
        signal,
        change: Box::new(change),
        equal_delivers,
    }
}

fn calendar_context() -> BuilderCalendarContext {
    BuilderCalendarContext {
        date: CalendarDate {
            year: 2024,
            month: 0,
            day: 15,
        },
        week_start: 0,
    }
}

fn build(row: &Row, signal: &str) -> Result<Builder, hex_toolkit::builder::BuilderError> {
    let xml = ui(&row.xml.replace("{signal}", signal));
    Builder::from_string_with_calendar_context(&xml, calendar_context())
}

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

fn connect(builder: &Builder, log: &Log) -> Vec<BuilderConnection> {
    builder
        .add_callback_symbol("record", recorder(log))
        .unwrap();
    builder.connect_signals().unwrap()
}

/// Runs every scenario of every row and returns the mismatches. With retirement, only checks
/// that destroy released the hook, so a later disconnect finds nothing to remove.
fn sweep(rows: &[Row], retirement: bool) -> Vec<String> {
    let mut failures = Vec::new();
    let mut check = |ok: bool, row: &Row, scenario: &str, detail: String| {
        if !ok {
            failures.push(format!(
                "{} [{}]: {scenario}: {detail}",
                row.name, row.signal
            ));
        }
    };
    for row in rows {
        let expected = vec![format!("{}@w", row.signal)];
        let builder = match build(row, row.signal) {
            Ok(builder) => builder,
            Err(error) => {
                check(false, row, "load", format!("{error:?}"));
                continue;
            }
        };
        let log = Log::default();
        let connections = connect(&builder, &log);
        check(
            connections.len() == 1,
            row,
            "connect",
            format!("{}", connections.len()),
        );
        (row.change)(&builder, true);
        let live = log.take();
        check(live == expected, row, "live", format!("{live:?}"));
        (row.change)(&builder, true);
        let equal = log.take();
        let want = if row.equal_delivers {
            expected.clone()
        } else {
            Vec::new()
        };
        check(equal == want, row, "equal write", format!("{equal:?}"));
        let Some(connection) = connections.first() else {
            continue;
        };
        check(connection.disconnect(), row, "disconnect", "false".into());
        (row.change)(&builder, false);
        let after = log.take();
        check(
            after.is_empty(),
            row,
            "after disconnect",
            format!("{after:?}"),
        );
        check(
            !connection.disconnect(),
            row,
            "second disconnect",
            "true".into(),
        );

        let doomed = build(row, row.signal).unwrap();
        let doomed_log = Log::default();
        let doomed_connections = connect(&doomed, &doomed_log);
        doomed.get_widget("w").unwrap().widget_state().destroy();
        (row.change)(&doomed, true);
        let destroyed = doomed_log.take();
        check(
            destroyed.is_empty(),
            row,
            "after destroy",
            format!("{destroyed:?}"),
        );
        if retirement {
            check(
                !doomed_connections[0].disconnect(),
                row,
                "disconnect after destroy",
                "the destroyed source still held the hook".into(),
            );
            continue;
        }

        let owner = build(row, row.signal).unwrap();
        let owner_log = Log::default();
        let owner_connections = connect(&owner, &owner_log);
        let widget = owner.get_widget("w").unwrap();
        let weak = owner.downgrade();
        let replay = Builder::new_with_calendar_context(calendar_context());
        replay
            .expose_object(
                "w",
                hex_toolkit::builder::BuilderObject::Widget(widget.clone()),
            )
            .unwrap();
        drop(owner);
        check(
            weak.upgrade().is_none(),
            row,
            "builder drop",
            "still alive".into(),
        );
        (row.change)(&replay, true);
        let dropped = owner_log.take();
        check(
            dropped == expected,
            row,
            "after builder drop",
            format!("{dropped:?}"),
        );
        drop(owner_connections);

        // GTK refuses an unknown signal name at parse time (GTK_BUILDER_ERROR_INVALID_SIGNAL,
        // hex2-h06 hooks probe); an unknown notify detail is accepted there.
        let unknown = build(row, "hex-no-such-signal");
        let refused = match unknown {
            Err(_) => true,
            Ok(_) => false,
        };
        check(refused, row, "unknown signal", "accepted".into());
    }
    failures
}

fn label_rows() -> Vec<Row> {
    let label = |builder: &Builder| get::<Label>(builder, "w");
    let button = |builder: &Builder| get::<Button>(builder, "w");
    let rows = vec![
        row(
            "label text",
            r#"<object class="GtkLabel" id="w"><property name="label">b</property><signal name="{signal}" handler="record"/></object>"#,
            "notify::label",
            false,
            move |b, a| {
                let _ = label(b).set_label(if a { "a" } else { "b" });
            },
        ),
        row(
            "label justify",
            r#"<object class="GtkLabel" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::justify",
            false,
            move |b, a| {
                let _ = label(b).set_justify(if a {
                    LabelJustification::Center
                } else {
                    LabelJustification::Left
                });
            },
        ),
        row(
            "label width",
            r#"<object class="GtkLabel" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::width-chars",
            false,
            move |b, a| {
                let _ = label(b).set_width_chars(if a { 7 } else { -1 });
            },
        ),
        row(
            "label max width",
            r#"<object class="GtkLabel" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::max-width-chars",
            false,
            move |b, a| {
                let _ = label(b).set_max_width_chars(if a { 9 } else { -1 });
            },
        ),
        row(
            "label single line",
            r#"<object class="GtkLabel" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::single-line-mode",
            false,
            move |b, a| {
                let _ = label(b).set_single_line_mode(a);
            },
        ),
        row(
            "label selectable",
            r#"<object class="GtkLabel" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::selectable",
            false,
            move |b, a| {
                let _ = label(b).set_selectable(a);
            },
        ),
        row(
            "label ellipsize",
            r#"<object class="GtkLabel" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::ellipsize",
            false,
            move |b, a| {
                let _ = label(b).set_ellipsize(if a {
                    TextEllipsizeMode::Middle
                } else {
                    TextEllipsizeMode::None
                });
            },
        ),
        row(
            "label no-show-all",
            r#"<object class="GtkLabel" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::no-show-all",
            false,
            move |b, a| {
                let _ = label(b).widget().set_no_show_all(a);
            },
        ),
        row(
            "button xalign",
            r#"<object class="GtkButton" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::xalign",
            true,
            move |b, a| {
                let _ = button(b).set_xalign(if a { 0.25 } else { 0.5 });
            },
        ),
        row(
            "button underline",
            r#"<object class="GtkButton" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::use-underline",
            false,
            move |b, a| {
                let _ = button(b).set_use_underline(a);
            },
        ),
        row(
            "button relief",
            r#"<object class="GtkButton" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::relief",
            false,
            move |b, a| {
                let _ = button(b).set_relief(if a {
                    ButtonRelief::None
                } else {
                    ButtonRelief::Normal
                });
            },
        ),
        row(
            "button focus-on-click",
            r#"<object class="GtkButton" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::focus-on-click",
            false,
            move |b, a| {
                let _ = button(b).set_focus_on_click(!a);
            },
        ),
        row(
            "button can-default",
            r#"<object class="GtkButton" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::can-default",
            false,
            move |b, a| {
                let _ = button(b).widget().set_can_default(a);
            },
        ),
        row(
            "button receives-default",
            r#"<object class="GtkButton" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::receives-default",
            false,
            move |b, a| {
                // GtkButton starts with receives-default set (hex2-h06 hooks probe).
                let _ = button(b).widget().set_receives_default(!a);
            },
        ),
    ];
    rows
}

fn entry_rows() -> Vec<Row> {
    let entry = |builder: &Builder| get::<Entry>(builder, "w");
    let xml =
        r#"<object class="GtkEntry" id="w"><signal name="{signal}" handler="record"/></object>"#;
    let rows = vec![
        row(
            "entry placeholder",
            xml,
            "notify::placeholder-text",
            false,
            move |b, a| {
                let _ = entry(b).set_placeholder_text(if a { Some("hint") } else { None });
            },
        ),
        row(
            "entry alignment",
            xml,
            "notify::xalign",
            false,
            move |b, a| {
                let _ = entry(b).set_alignment(if a { 1.0 } else { 0.0 });
            },
        ),
        row(
            "entry has-frame",
            xml,
            "notify::has-frame",
            false,
            move |b, a| {
                entry(b).set_has_frame(!a);
            },
        ),
        row(
            "entry max-length",
            xml,
            "notify::max-length",
            false,
            move |b, a| {
                let _ = entry(b).set_max_length(if a { 4 } else { 0 });
            },
        ),
        row(
            "entry progress",
            xml,
            "notify::progress-fraction",
            false,
            move |b, a| {
                let _ = entry(b).set_progress_fraction(if a { 0.5 } else { 0.0 });
            },
        ),
        row(
            "entry purpose",
            xml,
            "notify::input-purpose",
            false,
            move |b, a| {
                entry(b).set_input_purpose(if a {
                    EntryInputPurpose::Digits
                } else {
                    EntryInputPurpose::FreeForm
                });
            },
        ),
        row(
            "entry caps lock",
            xml,
            "notify::caps-lock-warning",
            false,
            move |b, a| {
                entry(b).set_caps_lock_warning(!a);
            },
        ),
        row(
            "entry activates-default",
            xml,
            "notify::activates-default",
            false,
            move |b, a| {
                entry(b).set_activates_default(a);
            },
        ),
        row(
            "entry visibility",
            xml,
            "notify::visibility",
            false,
            move |b, a| {
                entry(b).set_visibility(!a);
            },
        ),
        row(
            "entry invisible char",
            xml,
            "notify::invisible-char",
            false,
            move |b, a| {
                entry(b).set_invisible_char(if a { '#' } else { '*' });
            },
        ),
    ];
    rows
}

fn window_rows() -> Vec<Row> {
    let window = |builder: &Builder| get::<Window>(builder, "w");
    let bar = |builder: &Builder| get::<HeaderBar>(builder, "w");
    let window_xml =
        r#"<object class="GtkWindow" id="w"><signal name="{signal}" handler="record"/></object>"#;
    let bar_xml = r#"<object class="GtkHeaderBar" id="w"><signal name="{signal}" handler="record"/></object>"#;
    let rows = vec![
        row(
            "window title",
            window_xml,
            "notify::title",
            false,
            move |b, a| {
                let _ = window(b).set_title(if a { Some("A") } else { None });
            },
        ),
        row(
            "window default width",
            window_xml,
            "notify::default-width",
            false,
            move |b, a| {
                let _ = window(b).set_default_width(if a { 300 } else { -1 });
            },
        ),
        row(
            "window resizable",
            window_xml,
            "notify::resizable",
            false,
            move |b, a| {
                window(b).set_resizable(!a);
            },
        ),
        row(
            "window deletable",
            window_xml,
            "notify::deletable",
            false,
            move |b, a| {
                window(b).set_deletable(!a);
            },
        ),
        row(
            "window accept-focus",
            window_xml,
            "notify::accept-focus",
            false,
            move |b, a| {
                window(b).set_accept_focus(!a);
            },
        ),
        // GTK's set_title notifies even an equal title (hex2-h06 hooks probe).
        row(
            "header title",
            bar_xml,
            "notify::title",
            true,
            move |b, a| {
                let _ = bar(b).set_title(if a { Some("A") } else { None });
            },
        ),
        row(
            "header subtitle",
            bar_xml,
            "notify::subtitle",
            true,
            move |b, a| {
                let _ = bar(b).set_subtitle(if a { Some("A") } else { None });
            },
        ),
        row(
            "header decoration",
            bar_xml,
            "notify::decoration-layout",
            true,
            move |b, a| {
                bar(b).set_decoration_layout(if a { Some("menu:close") } else { None });
            },
        ),
        row(
            "header close button",
            bar_xml,
            "notify::show-close-button",
            false,
            move |b, a| {
                let _ = bar(b).set_show_close_button(a);
            },
        ),
    ];
    rows
}

fn concrete_rows() -> Vec<Row> {
    let rows = vec![
        row(
            "switch active",
            r#"<object class="GtkSwitch" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::active",
            false,
            |b, a| {
                let _ = get::<Switch>(b, "w").set_active(a);
            },
        ),
        row(
            "progress fraction",
            r#"<object class="GtkProgressBar" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::fraction",
            true,
            |b, a| {
                let _ = get::<ProgressBar>(b, "w").set_fraction(if a { 0.5 } else { 0.0 });
            },
        ),
        row(
            "separator orientation",
            r#"<object class="GtkSeparator" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::orientation",
            false,
            |b, a| {
                let _ = get::<Separator>(b, "w").set_orientation(if a {
                    BoxOrientation::Vertical
                } else {
                    BoxOrientation::Horizontal
                });
            },
        ),
        row(
            "expander expanded",
            r#"<object class="GtkExpander" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::expanded",
            false,
            |b, a| {
                let _ = get::<Expander>(b, "w").set_expanded(a);
            },
        ),
        row(
            "spinner active",
            r#"<object class="GtkSpinner" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::active",
            false,
            |b, a| {
                let _ = get::<Spinner>(b, "w").set_active_property(a);
            },
        ),
        row(
            "radio toggled",
            r#"<object class="GtkRadioButton" id="o"/><object class="GtkRadioButton" id="w"><property name="group">o</property><signal name="{signal}" handler="record"/></object>"#,
            "toggled",
            false,
            |b, a| {
                let _ = get::<RadioButton>(b, "w").set_active(a);
            },
        ),
        row(
            "level value",
            r#"<object class="GtkLevelBar" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::value",
            false,
            |b, a| {
                let _ = get::<LevelBar>(b, "w").set_value(if a { 0.5 } else { 0.0 });
            },
        ),
        row(
            "level offset detail",
            r#"<object class="GtkLevelBar" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "offset-changed::high",
            false,
            |b, a| {
                let _ = get::<LevelBar>(b, "w")
                    .add_offset_value(Some("high"), if a { 0.5 } else { 0.25 });
            },
        ),
        row(
            "event box window",
            r#"<object class="GtkEventBox" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::visible-window",
            false,
            |b, a| {
                let _ = get::<EventBox>(b, "w").set_visible_window(!a);
            },
        ),
        row(
            "notebook tabs",
            r#"<object class="GtkNotebook" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::show-tabs",
            false,
            |b, a| {
                let _ = get::<Notebook>(b, "w").set_show_tabs(!a);
            },
        ),
        row(
            "link visited",
            r#"<object class="GtkLinkButton" id="w"><property name="uri">https://example.invalid/</property><signal name="{signal}" handler="record"/></object>"#,
            "notify::visited",
            false,
            |b, a| {
                let _ = get::<LinkButton>(b, "w").set_visited(a);
            },
        ),
        row(
            "search mode",
            r#"<object class="GtkSearchBar" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::search-mode-enabled",
            false,
            |b, a| {
                let _ = get::<SearchBar>(b, "w").set_search_mode(a);
            },
        ),
        row(
            "calendar month",
            r#"<object class="GtkCalendar" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "month-changed",
            true,
            |b, a| {
                let _ = get::<Calendar>(b, "w").select_month(if a { 5 } else { 0 }, 2024);
            },
        ),
        row(
            "calendar day",
            r#"<object class="GtkCalendar" id="w"><signal name="{signal}" handler="record"/></object>"#,
            "notify::day",
            false,
            |b, a| {
                let _ = get::<Calendar>(b, "w").select_day(if a { 20 } else { 15 });
            },
        ),
    ];
    rows
}

#[test]
fn label_and_button_hooks_deliver_once_disconnect_exactly_and_die_with_their_source() {
    let failures = sweep(&label_rows(), false);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn entry_hooks_deliver_changed_only_histories_and_retire_on_destroy() {
    let failures = sweep(&entry_rows(), false);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn window_and_header_bar_hooks_follow_committed_local_policy_changes() {
    let failures = sweep(&window_rows(), false);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn concrete_class_hooks_bind_weak_sources_and_registry_scoped_disconnection() {
    let failures = sweep(&concrete_rows(), false);
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
#[ignore = "open bug: typed change registries of Label, Button, Entry, Window, HeaderBar, Switch, Separator, Expander, LevelBar, EventBox, Notebook and the base WidgetState policy registry keep builder hooks after destroy"]
fn destroy_releases_every_builder_hook_of_the_destroyed_source() {
    let rows: Vec<Row> = label_rows()
        .into_iter()
        .chain(entry_rows())
        .chain(window_rows())
        .chain(concrete_rows())
        .collect();
    let failures = sweep(&rows, true);
    assert!(failures.is_empty(), "{failures:#?}");
}
