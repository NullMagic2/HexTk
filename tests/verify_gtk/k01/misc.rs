//! Module: hex_toolkit.tests.verify_gtk.k01.misc
//! Purpose: Sweep GtkWidget native flags, geometry, action, direction, font, style and queue
//! members through every lifecycle phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: misc rows are "before|after" around one call that restores what it changed
//! (probes/widget_misc.out from V/probes/gtk-k01/widget_misc.c); queue rows count the draw and
//! size-allocate emissions within a settle period after each queue_* call
//! (probes/widget_queue.out from widget_queue.c). Each test checks one member group.

use crate::fixture::{fixture_font_map, on_scenario_stack};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::action::WidgetActionGroup;
use hex_toolkit::gdk_desktop::GdkFontOptions;
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::widget::{WidgetDirectionDefaults, WidgetState};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const MISC: &str = include_str!("probes/widget_misc.out");
const QUEUE: &str = include_str!("probes/widget_queue.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
/// Main-loop periods before and after each queue call (the probe waits 150 ms each; the
/// shorter ones keep the sweep fast and still cover a frame on Xvfb).
const QUEUE_SETTLE_BEFORE: Duration = Duration::from_millis(40);
const QUEUE_SETTLE_AFTER: Duration = Duration::from_millis(80);
const PREFIX: &str = "probe";
/// Writes HexTk refuses on a destroyed widget although GTK applies them.
const DESTROYED_REFUSED: [&str; 7] = [
    "set_has_window",
    "set_realized",
    "set_mapped",
    "set_support_multidevice",
    "insert_action_group",
    "set_font_options",
    "set_font_map",
];
/// HexTk rows replacing GTK's on a destroyed widget: refused inserts and retired text, style
/// and display services.
const DESTROYED_ROWS: [(&str, &str); 9] = [
    ("get_action_group", "null|null"),
    ("insert_action_group null", "0|0"),
    ("get_pango_context", "null|null"),
    ("create_pango_context", "null|null"),
    ("create_pango_layout", "null|null"),
    ("get_style_context", "null|null"),
    ("get_path", "error|error"),
    ("get_style", "null|null"),
    ("get_display", "null|null"),
];
/// Open row (ignored lone-widget test): GTK gives a lone widget the default display; HexTk has
/// no process-wide default display, so a widget outside any toplevel or screen has none.
const OPEN_ROWS: [(Phase, &str); 1] = [(Phase::Unrealized, "get_display")];

fn rect(rectangle: GdkRectangle) -> String {
    format!(
        "{},{} {}x{}",
        rectangle.x, rectangle.y, rectangle.width, rectangle.height
    )
}

fn object<T>(value: Option<T>) -> String {
    if value.is_some() { "object" } else { "null" }.to_owned()
}

fn code(direction: WidgetLayoutDirection) -> String {
    match direction {
        WidgetLayoutDirection::LeftToRight => "1",
        WidgetLayoutDirection::RightToLeft => "2",
    }
    .to_owned()
}

struct Steps(Vec<(&'static str, String)>);

impl Steps {
    /// The probe's STEP: read, call, read again, then restore.
    fn step<T, U>(
        &mut self,
        member: &'static str,
        read: impl Fn() -> String,
        call: impl FnOnce() -> T,
        restore: impl FnOnce() -> U,
    ) {
        let before = read();
        let _ = call();
        self.0.push((member, format!("{before}|{}", read())));
        let _ = restore();
    }

    fn read(&mut self, member: &'static str, read: impl Fn() -> String) {
        self.step(member, read, || (), || ());
    }
}

fn misc_rows(
    widget: &WidgetState,
    defaults: &WidgetDirectionDefaults,
) -> Vec<(&'static str, String)> {
    let mut steps = Steps(Vec::new());
    let flag = |value: bool| value.to_string();
    let has_window = widget.get_has_window();
    steps.step(
        "set_has_window",
        || flag(widget.get_has_window()),
        || widget.set_has_window(!has_window),
        || widget.set_has_window(has_window),
    );
    let realized = widget.get_realized();
    steps.step(
        "set_realized",
        || flag(widget.get_realized()),
        || widget.set_realized(!realized),
        || widget.set_realized(realized),
    );
    let mapped = widget.get_mapped();
    steps.step(
        "set_mapped",
        || flag(widget.get_mapped()),
        || widget.set_mapped(!mapped),
        || widget.set_mapped(mapped),
    );
    let multidevice = widget.get_support_multidevice();
    steps.step(
        "set_support_multidevice",
        || flag(widget.get_support_multidevice()),
        || widget.set_support_multidevice(!multidevice),
        || widget.set_support_multidevice(multidevice),
    );
    let target = GdkRectangle {
        x: 1,
        y: 2,
        width: 3,
        height: 4,
    };
    let old = widget.allocation();
    steps.step(
        "set_allocation",
        || rect(widget.allocation()),
        || widget.set_allocation(target),
        || widget.set_allocation(old),
    );
    let old = widget.clip();
    steps.step(
        "set_clip",
        || rect(widget.clip()),
        || widget.set_clip(target),
        || widget.set_clip(old),
    );
    steps.step(
        "set_composite_name",
        || object(widget.get_composite_name().ok().flatten()),
        || widget.set_composite_name("cname"),
        || (),
    );
    let prefixes = || {
        widget
            .list_action_prefixes()
            .map_or("error".to_owned(), |list| list.len().to_string())
    };
    let group = || object(widget.get_action_group(PREFIX).ok().flatten());
    steps.step(
        "insert_action_group",
        prefixes,
        || widget.insert_action_group(PREFIX, Some(WidgetActionGroup::new())),
        || (),
    );
    steps.read("get_action_group", group);
    steps.step(
        "insert_action_group null",
        prefixes,
        || widget.insert_action_group(PREFIX, None),
        || (),
    );
    steps.read("get_action_group missing", group);
    steps.step(
        "set_default_direction",
        || code(widget.direction()),
        || defaults.set_default_direction(WidgetLayoutDirection::RightToLeft),
        || defaults.set_default_direction(WidgetLayoutDirection::LeftToRight),
    );
    steps.read("get_default_direction", || {
        code(defaults.get_default_direction())
    });
    steps.step(
        "set_font_options",
        || object(widget.get_font_options()),
        || widget.set_font_options(Some(&Rc::new(GdkFontOptions::default()))),
        || widget.set_font_options(None),
    );
    let map = fixture_font_map();
    steps.step(
        "set_font_map",
        || object(widget.get_font_map()),
        || widget.set_font_map(Some(&map)),
        || widget.set_font_map(None),
    );
    steps.read("get_pango_context", || {
        object(widget.get_pango_context().ok())
    });
    steps.read("create_pango_context", || {
        object(widget.create_pango_context().ok())
    });
    steps.read("create_pango_layout", || {
        object(widget.create_pango_layout(Some("x")).ok())
    });
    steps.read("get_style_context", || {
        object(widget.get_style_context().ok())
    });
    steps.read("get_path", || {
        widget
            .get_path()
            .map_or("error".to_owned(), |path| path.length().to_string())
    });
    steps.read("get_style", || object(widget.get_style().ok()));
    steps.read("has_rc_style", || widget.has_rc_style().to_string());
    steps.read("get_display", || object(widget.get_display().ok()));
    steps.0
}

/// GTK's row, or HexTk's terminal-destroy row: a refused write keeps the before value.
fn expected(phase: Phase, member: &str, gtk: &str) -> String {
    if phase != Phase::Destroyed {
        return gtk.to_owned();
    }
    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(name, _)| *name == member) {
        return (*row).to_owned();
    }
    if DESTROYED_REFUSED.contains(&member) {
        let before = gtk.split('|').next().unwrap_or(gtk);
        return format!("{before}|{before}");
    }
    gtk.to_owned()
}

/// Sweeps the members; open rows are checked only with open set (the ignored test).
fn sweep_misc(title: &str, members: &[&str], open: bool) {
    let (title, members) = (
        title.to_owned(),
        members.iter().map(|m| (*m).to_owned()).collect::<Vec<_>>(),
    );
    on_scenario_stack(move || {
        let table = ProbeTable::parse(MISC, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::ALL {
            let defaults = WidgetDirectionDefaults::new(WidgetLayoutDirection::LeftToRight);
            let widget = WidgetState::new();
            widget.bind_direction_defaults(Some(&defaults)).unwrap();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            scene.settle_for(SETTLE);
            for (member, got) in misc_rows(&widget, &defaults) {
                if !members.iter().any(|wanted| wanted == member)
                    || OPEN_ROWS.contains(&(phase, member)) != open
                {
                    continue;
                }
                let gtk = table.want(&format!("{}|{member}", phase.label()));
                sweep.check(member, phase.label(), got, expected(phase, member, gtk));
            }
        }
        sweep.finish();
    });
}

#[test]
fn native_flag_setters_toggle_has_window_realized_mapped_and_multidevice_like_gtk() {
    sweep_misc(
        "native flag setters",
        &[
            "set_has_window",
            "set_realized",
            "set_mapped",
            "set_support_multidevice",
        ],
        false,
    );
}

#[test]
fn allocation_clip_and_composite_name_setters_are_guarded_like_gtk() {
    sweep_misc(
        "geometry setters",
        &["set_allocation", "set_clip", "set_composite_name"],
        false,
    );
}

#[test]
fn action_groups_insert_list_and_remove_by_prefix_in_every_phase() {
    sweep_misc(
        "action groups",
        &[
            "insert_action_group",
            "get_action_group",
            "insert_action_group null",
            "get_action_group missing",
        ],
        false,
    );
}

#[test]
fn default_direction_reaches_existing_widgets_and_reads_back() {
    sweep_misc(
        "default direction",
        &["set_default_direction", "get_default_direction"],
        false,
    );
}

#[test]
fn font_and_text_context_members_answer_like_gtk_in_every_phase() {
    sweep_misc(
        "font and text contexts",
        &[
            "set_font_options",
            "set_font_map",
            "get_pango_context",
            "create_pango_context",
            "create_pango_layout",
        ],
        false,
    );
}

#[test]
#[ignore = "open: GTK gives a lone widget the default display; HexTk has no process-wide default display (cross-area)"]
fn lone_widget_reads_the_default_display_like_gtk() {
    sweep_misc("lone widget display", &["get_display"], true);
}

#[test]
fn style_members_and_display_answer_like_gtk_in_every_phase() {
    sweep_misc(
        "style members",
        &[
            "get_style_context",
            "get_path",
            "get_style",
            "has_rc_style",
            "get_display",
        ],
        false,
    );
}

type QueueCall = fn(&WidgetState);

const QUEUE_CALLS: [(&str, QueueCall); 8] = [
    ("nothing", |_| {}),
    ("queue_draw", |widget| {
        let _ = widget.queue_draw();
    }),
    ("queue_draw_area", |widget| {
        let _ = widget.queue_draw_area(0, 0, 5, 5);
    }),
    ("queue_draw_region", |widget| {
        let area = GdkRectangle {
            x: 0,
            y: 0,
            width: 5,
            height: 5,
        };
        let _ = widget.queue_draw_region(&[area]);
    }),
    ("queue_resize", |widget| {
        let _ = widget.queue_resize();
    }),
    ("queue_resize_no_redraw", |widget| {
        let _ = widget.queue_resize_no_redraw();
    }),
    ("queue_allocate", |widget| {
        let _ = widget.queue_allocate();
    }),
    ("queue_compute_expand", |widget| {
        let _ = widget.queue_compute_expand();
    }),
];

#[test]
fn queue_members_draw_and_allocate_only_a_mapped_widget_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(QUEUE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("queue members");
        for phase in Phase::ALL {
            for (member, call) in QUEUE_CALLS {
                let widget = WidgetState::new();
                let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
                scene.settle_for(QUEUE_SETTLE_BEFORE);
                let (draws, allocations) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
                if phase != Phase::Destroyed {
                    let sink = draws.clone();
                    widget
                        .connect_draw(move |_| {
                            sink.set(sink.get() + 1);
                            false
                        })
                        .unwrap();
                    let sink = allocations.clone();
                    widget
                        .connect_size_allocate(move |_| sink.set(sink.get() + 1))
                        .unwrap();
                }
                call(&widget);
                scene.settle_for(QUEUE_SETTLE_AFTER);
                let got = format!("{},{}", i32::from(draws.get() > 0), allocations.get());
                let want = table.want(&format!("{}|{member}", phase.label()));
                sweep.check(member, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}
