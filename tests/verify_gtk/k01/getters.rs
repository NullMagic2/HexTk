//! Module: hex_toolkit.tests.verify_gtk.k01.getters
//! Purpose: Sweep the GtkWidget getters through every lifecycle phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A fresh base widget is placed by the Scene in each phase (plus the phase where
//! its toplevel is destroyed under it) and every getter is read; the rows are compared with
//! probes/widget_getters.out, printed by V/probes/gtk-k01/widget_getters.c from the same calls
//! on ProbeWidget, the probe's windowless GtkWidget twin of WidgetState::new().

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::widget::{WidgetLegacyState, WidgetState};
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutDirection, WidgetRequestMode};
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/widget_getters.out");
const KEY_FIELDS: usize = 2;
/// The probe waits this long after placing before reading, so allocation has settled.
const SETTLE_AFTER_PLACE: Duration = Duration::from_millis(50);
/// The C twin's type name stands for the base widget's GtkWidget.
const PROBE_TYPE_NAME: &str = "ProbeWidget";
const BASE_TYPE_NAME: &str = "GtkWidget";
const WINDOW_TYPE_NAME: &str = "GtkWindow";
const OPACITY_SCALE: f64 = 1000.0;
/// Reads HexTk answers differently on a destroyed widget, by its terminal-destroy policy: the
/// effective sensitivity guard of input routing fails closed and class measurement is refused.
const DESTROYED_POLICY: [(&str, &str); 3] = [
    ("is_sensitive", "false"),
    ("get_preferred_width", "error"),
    ("get_preferred_height", "error"),
];

fn rect(rectangle: GdkRectangle) -> String {
    format!(
        "{},{} {}x{}",
        rectangle.x, rectangle.y, rectangle.width, rectangle.height
    )
}

/// "self", "window" or "null" for a widget the getter returned (the probe's who()).
fn who(widget: Option<WidgetState>) -> String {
    match widget.map(|widget| widget.get_name()) {
        None => "null".to_owned(),
        Some(name) if &*name == BASE_TYPE_NAME => "self".to_owned(),
        Some(name) if &*name == WINDOW_TYPE_NAME => "window".to_owned(),
        Some(_) => "other".to_owned(),
    }
}

fn object<T>(value: Option<T>) -> String {
    if value.is_some() { "object" } else { "null" }.to_owned()
}

/// GtkAlign values as the probe prints them.
fn align(alignment: WidgetAlignment) -> i32 {
    match alignment {
        WidgetAlignment::Fill => 0,
        WidgetAlignment::Start => 1,
        WidgetAlignment::End => 2,
        WidgetAlignment::Center => 3,
        WidgetAlignment::Baseline => 4,
    }
}

fn legacy(state: WidgetLegacyState) -> i32 {
    match state {
        WidgetLegacyState::Normal => 0,
        WidgetLegacyState::Active => 1,
        WidgetLegacyState::Prelight => 2,
        WidgetLegacyState::Selected => 3,
        WidgetLegacyState::Insensitive => 4,
        WidgetLegacyState::Inconsistent => 5,
        WidgetLegacyState::Focused => 6,
    }
}

/// Every getter of the probe's dump(), in the same order and format.
fn dump(widget: &WidgetState) -> Vec<(&'static str, String)> {
    let direction = match widget.direction() {
        WidgetLayoutDirection::LeftToRight => 1,
        WidgetLayoutDirection::RightToLeft => 2,
    };
    let mode = match widget.request_mode() {
        Ok(WidgetRequestMode::HeightForWidth) => 0,
        Ok(WidgetRequestMode::WidthForHeight) => 1,
        Ok(WidgetRequestMode::ConstantSize) => 2,
        Err(_) => -1,
    };
    let (request_width, request_height) = widget.size_request().as_signed();
    let name = widget.get_name().replace(BASE_TYPE_NAME, PROBE_TYPE_NAME);
    let bool_of = |value: Result<bool, _>| value.map_or("error".to_owned(), |v| v.to_string());
    vec![
        ("get_realized", widget.get_realized().to_string()),
        ("get_mapped", widget.get_mapped().to_string()),
        ("get_visible", widget.is_visible().to_string()),
        ("is_visible", widget.is_effectively_visible().to_string()),
        ("is_drawable", widget.is_drawable().to_string()),
        ("get_has_window", widget.get_has_window().to_string()),
        ("get_window", object(widget.get_window())),
        (
            "get_parent_window",
            object(widget.get_parent_window().ok().flatten()),
        ),
        ("get_parent", who(widget.container_parent())),
        ("is_toplevel", widget.is_toplevel().to_string()),
        ("get_toplevel", who(widget.get_toplevel().ok())),
        ("get_child_visible", widget.is_child_visible().to_string()),
        ("get_sensitive", widget.is_sensitive().to_string()),
        (
            "is_sensitive",
            widget.is_effectively_sensitive().to_string(),
        ),
        ("get_allocation", rect(widget.allocation())),
        ("get_allocated_width", widget.allocated_width().to_string()),
        (
            "get_allocated_height",
            widget.allocated_height().to_string(),
        ),
        (
            "get_allocated_baseline",
            widget.allocated_baseline().to_string(),
        ),
        ("get_clip", rect(widget.clip())),
        ("has_focus", widget.has_focus().to_string()),
        ("is_focus", widget.is_focus().to_string()),
        ("has_default", widget.has_default().to_string()),
        ("has_grab", bool_of(widget.has_grab())),
        ("has_visible_focus", bool_of(widget.has_visible_focus())),
        ("has_screen", widget.has_screen().to_string()),
        (
            "get_scale_factor",
            widget
                .get_integer_scale_factor()
                .map_or("error".to_owned(), |scale| scale.to_string()),
        ),
        ("get_direction", direction.to_string()),
        (
            "get_state_flags",
            format!("0x{:x}", widget.get_state_flags().bits()),
        ),
        ("get_state", legacy(widget.get_state()).to_string()),
        ("in_destruction", widget.is_in_destruction().to_string()),
        ("get_request_mode", mode.to_string()),
        (
            "get_preferred_width",
            widget
                .get_preferred_width()
                .map_or("error".to_owned(), |size| size.minimum.to_string()),
        ),
        (
            "get_preferred_height",
            widget
                .get_preferred_height()
                .map_or("error".to_owned(), |size| size.minimum.to_string()),
        ),
        ("get_tooltip_window", object(widget.get_tooltip_window())),
        (
            "get_tooltip_text",
            widget
                .get_tooltip_text()
                .map_or("null", |_| "set")
                .to_owned(),
        ),
        (
            "get_composite_name",
            match widget.get_composite_name() {
                Ok(Some(_)) => "set".to_owned(),
                Ok(None) => "null".to_owned(),
                Err(_) => "error".to_owned(),
            },
        ),
        ("get_name", name),
        (
            "get_frame_clock",
            object(widget.bound_frame_clock().ok().flatten()),
        ),
        ("get_events", format!("0x{:x}", widget.get_events().bits())),
        (
            "get_support_multidevice",
            widget.get_support_multidevice().to_string(),
        ),
        ("get_no_show_all", widget.no_show_all().to_string()),
        ("get_focus_on_click", widget.focus_on_click().to_string()),
        (
            "get_halign",
            align(widget.horizontal_alignment()).to_string(),
        ),
        (
            "get_valign_with_baseline",
            align(widget.vertical_alignment_with_baseline()).to_string(),
        ),
        ("get_margin_start", widget.margin_start().to_string()),
        ("get_margin_top", widget.margin_top().to_string()),
        ("get_margin_bottom", widget.margin_bottom().to_string()),
        (
            "get_hexpand_set",
            widget.horizontal_expand_set().to_string(),
        ),
        ("get_vexpand", widget.vertical_expand().to_string()),
        (
            "get_opacity",
            ((widget.get_opacity() * OPACITY_SCALE) as i32).to_string(),
        ),
        ("get_app_paintable", widget.get_app_paintable().to_string()),
        (
            "get_double_buffered",
            widget.get_double_buffered().to_string(),
        ),
        ("get_can_default", widget.can_default().to_string()),
        (
            "get_receives_default",
            widget.receives_default().to_string(),
        ),
        ("get_can_focus", widget.can_focus().to_string()),
        (
            "get_size_request",
            rect(GdkRectangle {
                x: 0,
                y: 0,
                width: request_width,
                height: request_height,
            }),
        ),
    ]
}

/// Reads every member of the group in every phase (plus owner-dropped) against the table.
fn sweep_getters(title: &str, members: &'static [&'static str]) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::WITH_OWNER_DROP {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            scene.settle_for(SETTLE_AFTER_PLACE);
            let destroyed = matches!(phase, Phase::Destroyed | Phase::OwnerDropped);
            for (member, got) in dump(&widget) {
                if !members.contains(&member) {
                    continue;
                }
                let mut want = table.want(&format!("{}|{member}", phase.label()));
                if let Some((_, policy)) = DESTROYED_POLICY
                    .iter()
                    .find(|(name, _)| destroyed && *name == member)
                {
                    want = policy;
                }
                sweep.check(member, phase.label(), got.as_str(), want);
            }
        }
        assert_eq!(
            sweep.rows(),
            members.len() * Phase::WITH_OWNER_DROP.len(),
            "every member of the group is read in every phase"
        );
        sweep.finish();
    });
}

#[test]
fn realization_and_native_getters_read_like_gtk_in_every_phase() {
    sweep_getters(
        "realization and native getters",
        &[
            "get_realized",
            "get_mapped",
            "get_visible",
            "is_visible",
            "is_drawable",
            "get_has_window",
            "get_window",
            "get_parent_window",
            "get_frame_clock",
            "has_screen",
            "get_scale_factor",
            "get_events",
            "get_support_multidevice",
        ],
    );
}

#[test]
fn hierarchy_and_identity_getters_read_like_gtk_in_every_phase() {
    sweep_getters(
        "hierarchy getters",
        &[
            "get_parent",
            "is_toplevel",
            "get_toplevel",
            "get_child_visible",
            "in_destruction",
            "get_composite_name",
            "get_name",
            "get_tooltip_window",
            "get_tooltip_text",
        ],
    );
}

#[test]
fn geometry_and_request_getters_read_like_gtk_in_every_phase() {
    sweep_getters(
        "geometry getters",
        &[
            "get_allocation",
            "get_allocated_width",
            "get_allocated_height",
            "get_allocated_baseline",
            "get_clip",
            "get_request_mode",
            "get_preferred_width",
            "get_preferred_height",
            "get_size_request",
            "get_halign",
            "get_valign_with_baseline",
            "get_margin_start",
            "get_margin_top",
            "get_margin_bottom",
            "get_hexpand_set",
            "get_vexpand",
        ],
    );
}

#[test]
fn focus_state_and_policy_getters_read_like_gtk_in_every_phase() {
    sweep_getters(
        "focus and state getters",
        &[
            "get_sensitive",
            "is_sensitive",
            "has_focus",
            "is_focus",
            "has_default",
            "has_grab",
            "has_visible_focus",
            "get_direction",
            "get_state_flags",
            "get_state",
            "get_no_show_all",
            "get_focus_on_click",
            "get_opacity",
            "get_app_paintable",
            "get_double_buffered",
            "get_can_default",
            "get_receives_default",
            "get_can_focus",
        ],
    );
}
