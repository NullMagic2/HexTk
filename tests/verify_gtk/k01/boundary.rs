//! Module: hex_toolkit.tests.verify_gtk.k01.boundary
//! Purpose: Sweep the guarded and clamped inputs of the GtkWidget methods against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row feeds one input that GTK guards with g_return_if_fail or clamps to a
//! fresh base widget and reads back the value it would change; rows are compared with
//! probes/widget_boundary.out, printed by V/probes/gtk-k01/widget_boundary.c. Where GTK prints a
//! CRITICAL and returns, HexTk must leave the same state (its typed error is not compared).

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::widget::{Label, WidgetFocusDirection, WidgetState, WidgetStateFlags};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAxisSize, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;

const TABLE: &str = include_str!("probes/widget_boundary.out");
const KEY_FIELDS: usize = 2;
/// Value the probe gives every output before a guarded call; untouched outputs keep it.
const UNTOUCHED: i32 = -7;
const PRESET_REQUEST: i32 = 7;
const PRESET_OPACITY: f64 = 0.75;
const BASE_TYPE_NAME: &str = "GtkWidget";
const PROBE_TYPE_NAME: &str = "ProbeWidget";

/// Compares rows "member|case" -> "result|state" with the table.
fn compare(title: &str, rows: Vec<(String, String)>) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new(title);
    for (key, got) in rows {
        sweep.check(&key, "boundary", got.as_str(), table.want(&key));
    }
    sweep.finish();
}

fn row(member: &str, case: &str, result: &str, state: &str) -> (String, String) {
    (format!("{member}|{case}"), format!("{result}|{state}"))
}

fn rect(rectangle: GdkRectangle) -> String {
    format!(
        "{},{} {}x{}",
        rectangle.x, rectangle.y, rectangle.width, rectangle.height
    )
}

fn at(x: i32, y: i32, width: i32, height: i32) -> GdkRectangle {
    GdkRectangle {
        x,
        y,
        width,
        height,
    }
}

fn request(widget: &WidgetState) -> String {
    let (width, height) = widget.size_request().as_signed();
    format!("{width}x{height}")
}

fn flags(widget: &WidgetState) -> String {
    format!("0x{:x}", widget.get_state_flags().bits())
}

/// An axis measurement the way the probe prints it; a refused call leaves the outputs as set.
fn measured<E>(result: Result<WidgetAxisSize, E>) -> String {
    match result {
        Ok(size) => format!("{},{}", size.minimum, size.natural),
        Err(_) => format!("{UNTOUCHED},{UNTOUCHED}"),
    }
}

fn both(first: WidgetStateFlags, second: WidgetStateFlags) -> WidgetStateFlags {
    WidgetStateFlags::from_bits(first.bits() | second.bits()).unwrap()
}

fn named_box(name: &str) -> WidgetBox {
    let widget_box = WidgetBox::new(BoxOrientation::Vertical, 0);
    widget_box.widget().set_name(Some(name)).unwrap();
    widget_box
}

#[test]
fn size_request_opacity_and_margins_refuse_or_clamp_inputs_like_gtk() {
    let mut rows = Vec::new();
    for (width, height) in [(-2, 10), (10, -2), (-1, -1), (0, 0), (5, -1), (i32::MAX, 3)] {
        let widget = WidgetState::new();
        widget
            .set_size_request(PRESET_REQUEST, PRESET_REQUEST)
            .unwrap();
        let _ = widget.set_size_request(width, height);
        let case = format!("{width},{height}");
        rows.push(row("set_size_request", &case, "-", &request(&widget)));
    }
    for (case, value) in [
        ("-1", -1.0),
        ("2", 2.0),
        ("0", 0.0),
        ("1", 1.0),
        ("0.25", 0.25),
        ("nan", f64::NAN),
        ("inf", f64::INFINITY),
    ] {
        let widget = WidgetState::new();
        widget.set_opacity(PRESET_OPACITY).unwrap();
        let _ = widget.set_opacity(value);
        let state = format!("{:.3}", widget.get_opacity());
        rows.push(row("set_opacity", case, "-", &state));
    }
    for margin in [-5i16, 0, i16::MAX] {
        let widget = WidgetState::new();
        let _ = widget.set_margin_start(margin);
        let _ = widget.set_margin_end(margin);
        let _ = widget.set_margin_top(margin);
        let _ = widget.set_margin_bottom(margin);
        let case = margin.to_string();
        let (left, right) = if margin == 0 {
            (3, 4)
        } else {
            (margin, margin)
        };
        rows.push(row(
            "set_margin_start",
            &case,
            "-",
            &widget.margin_start().to_string(),
        ));
        rows.push(row(
            "set_margin_end",
            &case,
            "-",
            &widget.margin_end().to_string(),
        ));
        rows.push(row(
            "set_margin_top",
            &case,
            "-",
            &widget.margin_top().to_string(),
        ));
        let bottom = widget.margin_bottom().to_string();
        rows.push(row("set_margin_bottom", &case, "-", &bottom));
        let _ = widget.set_margin_left(left);
        let _ = widget.set_margin_right(right);
        rows.push(row(
            "set_margin_left",
            &case,
            "-",
            &widget.margin_left().to_string(),
        ));
        rows.push(row(
            "set_margin_right",
            &case,
            "-",
            &widget.margin_right().to_string(),
        ));
    }
    compare("size request, opacity and margin inputs", rows);
}

#[test]
fn size_allocate_raises_negative_and_zero_sizes_to_one_and_drops_a_free_baseline() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let mut rows = Vec::new();
        for allocation in [at(0, 0, -5, -5), at(3, 4, 0, 0), at(2, 2, 10, 6)] {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
            let _ = widget.size_allocate(allocation);
            let case = rect(allocation);
            rows.push(row("size_allocate", &case, "-", &rect(widget.allocation())));
            let _ = widget.size_allocate_with_baseline(allocation, -5);
            let state = format!(
                "{} b{}",
                rect(widget.allocation()),
                widget.allocated_baseline()
            );
            let case = format!("{case} b-5");
            rows.push(row("size_allocate_with_baseline", &case, "-", &state));
        }
        compare("size allocation inputs", rows);
    });
}

#[test]
fn hierarchy_guards_refuse_a_second_parent_and_a_self_parent_and_answer_ancestry() {
    let first = named_box("first");
    let second = named_box("second");
    let widget = WidgetState::new();
    let mut rows = Vec::new();
    widget.set_parent(&first.widget()).unwrap();
    assert!(widget.set_parent(&second.widget()).is_err());
    let parent = widget.container_parent().map(|parent| parent.get_name());
    let state = if parent.as_deref() == Some("first") {
        "first"
    } else {
        "other"
    };
    rows.push(row("set_parent", "already parented", "-", state));
    widget.unparent().unwrap();
    widget.unparent().unwrap();
    let state = if widget.container_parent().is_some() {
        "parented"
    } else {
        "null"
    };
    rows.push(row("unparent", "twice", "-", state));
    assert!(first.widget().set_parent(&first.widget()).is_err());
    let state = if first.widget().container_parent().is_some() {
        "parented"
    } else {
        "null"
    };
    rows.push(row("set_parent", "self", "-", state));
    let ancestor = |candidate: &WidgetState| widget.is_ancestor(candidate).unwrap().to_string();
    rows.push(row("is_ancestor", "self", &ancestor(&widget), "-"));
    rows.push(row(
        "is_ancestor",
        "unrelated",
        &ancestor(&first.widget()),
        "-",
    ));
    OwnedWidget::new(first.clone())
        .add_child(&OwnedWidget::new(widget.clone()))
        .unwrap();
    rows.push(row(
        "is_ancestor",
        "parent",
        &ancestor(&first.widget()),
        "-",
    ));
    let window = widget.get_ancestor::<Window>().unwrap();
    let state = if window.is_some() { "object" } else { "null" };
    rows.push(row("get_ancestor", "window type", state, "-"));
    let found = widget.get_ancestor::<WidgetBox>().unwrap();
    let is_first = found.is_some_and(|found| &*found.widget_state().get_name() == "first");
    let state = if is_first { "parent" } else { "null" };
    rows.push(row("get_ancestor", "box type", state, "-"));
    let translated = widget
        .translate_coordinates(&second.widget(), 5, 6)
        .unwrap();
    let (x, y) = translated.unwrap_or((99, 99));
    let state = format!("{x},{y}");
    let result = translated.is_some().to_string();
    rows.push(row("translate_coordinates", "unrelated", &result, &state));
    compare("hierarchy guards", rows);
}

#[test]
fn a_realized_widget_intersects_rectangles_and_guards_events_and_draw_areas() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let widget = WidgetState::new();
        let _placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
        let mut rows = Vec::new();
        for area in [
            at(200, 200, 5, 5),
            at(10, 10, 0, 0),
            at(-5, -5, 10, 10),
            at(90, 70, 50, 50),
        ] {
            let found = widget.intersect(&area).unwrap();
            let state = found.map_or("-".to_owned(), rect);
            let result = found.is_some().to_string();
            rows.push(row("intersect", &rect(area), &result, &state));
        }
        let _ = widget.set_events(GdkEventMask::KEY_PRESS);
        let state = format!("0x{:x}", widget.get_events().bits());
        rows.push(row("set_events", "realized", "-", &state));
        let added = widget.add_events(GdkEventMask::KEY_PRESS);
        scene
            .runtime()
            .context()
            .wait_future(added, crate::sweep::SETTLE_DEADLINE)
            .expect("add_events finishes")
            .unwrap();
        let state = format!("0x{:x}", widget.get_events().bits());
        rows.push(row("add_events", "realized", "-", &state));
        let _ = widget.queue_draw_area(0, 0, -1, 5);
        rows.push(row("queue_draw_area", "negative width", "-", "no-crash"));
        compare("realized widget inputs", rows);
    });
}

#[test]
fn state_flags_leave_the_direction_bits_to_the_direction() {
    let widget = WidgetState::new();
    let mut rows = Vec::new();
    let _ = widget.set_state_flags(WidgetStateFlags::DIR_RTL, false);
    rows.push(row("set_state_flags", "dir-rtl", "-", &flags(&widget)));
    let pair = both(WidgetStateFlags::PRELIGHT, WidgetStateFlags::ACTIVE);
    let _ = widget.set_state_flags(pair, true);
    rows.push(row(
        "set_state_flags",
        "clear+prelight+active",
        "-",
        &flags(&widget),
    ));
    let pair = both(WidgetStateFlags::DIR_LTR, WidgetStateFlags::ACTIVE);
    let _ = widget.unset_state_flags(pair);
    rows.push(row(
        "unset_state_flags",
        "dir-ltr+active",
        "-",
        &flags(&widget),
    ));
    let _ = widget.unset_state_flags(WidgetStateFlags::NORMAL);
    rows.push(row("unset_state_flags", "none", "-", &flags(&widget)));
    let _ = widget.set_state_flags(WidgetStateFlags::INSENSITIVE, false);
    let state = format!(
        "{} sensitive={} is={}",
        flags(&widget),
        widget.is_sensitive(),
        widget.is_effectively_sensitive()
    );
    rows.push(row("set_state_flags", "insensitive", "-", &state));
    let widget = WidgetState::new();
    let direction = |widget: &WidgetState| match widget.direction() {
        WidgetLayoutDirection::LeftToRight => 1,
        WidgetLayoutDirection::RightToLeft => 2,
    };
    widget
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    let state = format!("{} flags={}", direction(&widget), flags(&widget));
    rows.push(row("set_direction", "rtl", "-", &state));
    widget.set_direction(None).unwrap();
    let state = format!("{} flags={}", direction(&widget), flags(&widget));
    rows.push(row("set_direction", "none", "-", &state));
    compare("state flag and direction inputs", rows);
}

#[test]
fn empty_names_and_tooltips_reset_and_tooltip_markup_keeps_line_breaks() {
    let widget = WidgetState::new();
    let mut rows = Vec::new();
    let set_or_null = |value: Option<String>| if value.is_some() { "set" } else { "null" };
    widget.set_name(Some("")).unwrap();
    rows.push(row(
        "set_name",
        "empty",
        "-",
        &format!("[{}]", widget.get_name()),
    ));
    widget.set_name(None).unwrap();
    let name = widget.get_name().replace(BASE_TYPE_NAME, PROBE_TYPE_NAME);
    rows.push(row("set_name", "null", "-", &format!("[{name}]")));
    let tooltip = |widget: &WidgetState, markup: bool| {
        let value = if markup {
            widget.get_tooltip_markup()
        } else {
            widget.get_tooltip_text()
        };
        format!("{} has={}", set_or_null(value), widget.get_has_tooltip())
    };
    widget.set_tooltip_text(Some("")).unwrap();
    rows.push(row(
        "set_tooltip_text",
        "empty",
        "-",
        &tooltip(&widget, false),
    ));
    widget.set_tooltip_text(Some("a\r\nb")).unwrap();
    let markup = widget.get_tooltip_markup().unwrap_or_default();
    let escaped = markup.replace('\r', "\\r").replace('\n', "\\n");
    rows.push(row("set_tooltip_text", "crlf", "-", &escaped));
    widget.set_tooltip_markup(Some("")).unwrap();
    rows.push(row(
        "set_tooltip_markup",
        "empty",
        "-",
        &tooltip(&widget, true),
    ));
    widget.set_tooltip_markup(Some("x &amp; y")).unwrap();
    let text = widget.get_tooltip_text().unwrap_or_default();
    rows.push(row(
        "set_tooltip_markup",
        "entity",
        "-",
        &format!("text={text}"),
    ));
    widget.set_tooltip_text(None).unwrap();
    rows.push(row(
        "set_tooltip_text",
        "null",
        "-",
        &tooltip(&widget, false),
    ));
    compare("name and tooltip inputs", rows);
}

#[test]
fn mnemonic_labels_list_duplicates_and_ignore_removing_an_absent_label() {
    let widget = WidgetState::new();
    let (label, other) = (Label::new("x"), Label::new("y"));
    let mut rows = Vec::new();
    let _ = widget.add_mnemonic_label(&label);
    let _ = widget.add_mnemonic_label(&label);
    let count = || widget.list_mnemonic_labels().len().to_string();
    rows.push(row("add_mnemonic_label", "twice", "-", &count()));
    widget.remove_mnemonic_label(&other);
    rows.push(row("remove_mnemonic_label", "absent", "-", &count()));
    widget.remove_mnemonic_label(&label);
    rows.push(row("remove_mnemonic_label", "once", "-", &count()));
    compare("mnemonic label inputs", rows);
}

#[test]
fn a_plain_widget_refuses_activation_focus_default_and_negative_for_sizes() {
    let widget = WidgetState::new();
    let mut rows = Vec::new();
    let answer = |result: Result<bool, _>| result.map_or("error".to_owned(), |v| v.to_string());
    rows.push(row(
        "activate",
        "no activate signal",
        &answer(widget.activate()),
        "-",
    ));
    let result = answer(widget.mnemonic_activate(false));
    let state = format!("focus={}", widget.has_focus());
    rows.push(row("mnemonic_activate", "sensitive", &result, &state));
    widget.set_sensitive(false).unwrap();
    let result = answer(widget.mnemonic_activate(false));
    rows.push(row("mnemonic_activate", "insensitive", &result, "-"));
    widget.set_sensitive(true).unwrap();
    let _ = widget.grab_focus();
    let state = format!("has={} is={}", widget.has_focus(), widget.is_focus());
    rows.push(row("grab_focus", "cannot focus", "-", &state));
    let _ = widget.grab_default();
    let state = format!("has={}", widget.has_default());
    rows.push(row("grab_default", "cannot default", "-", &state));
    let keynav = |direction| answer(widget.keynav_failed(direction));
    rows.push(row(
        "keynav_failed",
        "tab",
        &keynav(WidgetFocusDirection::TabForward),
        "-",
    ));
    rows.push(row(
        "keynav_failed",
        "down",
        &keynav(WidgetFocusDirection::Down),
        "-",
    ));
    let result = answer(widget.child_focus(WidgetFocusDirection::TabForward));
    rows.push(row("child_focus", "cannot focus", &result, "-"));
    let threshold = |x, y| answer(widget.drag_check_threshold(x, y, 5, 5));
    rows.push(row(
        "drag_check_threshold",
        "no motion",
        &threshold(5, 5),
        "-",
    ));
    let far = answer(widget.drag_check_threshold(0, 0, 100, 0));
    rows.push(row("drag_check_threshold", "far", &far, "-"));
    let state = measured(widget.get_preferred_height_for_width(-5));
    rows.push(row("get_preferred_height_for_width", "-5", "-", &state));
    let state = measured(widget.get_preferred_width_for_height(-5));
    rows.push(row("get_preferred_width_for_height", "-5", "-", &state));
    let (size, baselines) = widget
        .get_preferred_height_and_baseline_for_width(-1)
        .unwrap();
    let state = format!(
        "{},{} b{},{}",
        size.minimum, size.natural, baselines.minimum, baselines.natural
    );
    rows.push(row(
        "get_preferred_height_and_baseline_for_width",
        "-1",
        "-",
        &state,
    ));
    compare("activation, focus and measurement inputs", rows);
}
