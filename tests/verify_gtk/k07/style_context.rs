//! Module: hex_toolkit.tests.verify_gtk.k07.style_context
//! Purpose: Sweep the GtkStyleContext members of a gtk_style_context_new() context (defaults,
//! classes, regions, state and direction, junction sides, scale, parent, screen, frame clock,
//! path, save/restore, providers, invalidate, the deprecated animation calls) with the notify
//! names and "changed" emissions of every write, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/style_context.out (V/probes/gtk-k07/style_context.c). The context is
//! StyleContext::new_for_screen on an in-memory screen and private StyleEnvironment (GTK's
//! default screen). GTK counts "changed" per validation pass (a parent change validates four
//! times); the rows compare whether the write emitted "changed" at all.

use crate::gtk_k07_support::{KEY_FIELDS, Rows, flag, list};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::css::CssProvider;
use hex_toolkit::frame_pacing::GdkFrameClock;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_context::{
    LegacyStyleState, STYLE_PROVIDER_PRIORITY_APPLICATION, StyleAnimatableRegion, StyleContext,
    StyleDirection, StyleEnvironment, StyleJunctionSides,
};
use hex_toolkit::widget_path::{
    WidgetPath, WidgetPathRegionFlags, WidgetPathState, WidgetPathTypes,
};
use std::cell::{Cell, RefCell};
use std::num::NonZeroU64;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/style_context.out");
const ODD_CLASSES: [&str; 5] = ["", "a b", "1x", "-x", "x.y"];

struct Ctx {
    context: StyleContext,
    changed: Rc<Cell<usize>>,
    notes: Rc<RefCell<Vec<&'static str>>>,
}

impl Ctx {
    fn new(screen: &GdkScreen, environment: &StyleEnvironment) -> Self {
        let context = StyleContext::new_for_screen(screen, environment).unwrap();
        let changed = Rc::new(Cell::new(0));
        let notes = Rc::new(RefCell::new(Vec::new()));
        let count = changed.clone();
        context.connect_changed(move |_| count.set(count.get() + 1));
        let names = notes.clone();
        context.connect_notify(move |name| names.borrow_mut().push(*name));
        Self {
            context,
            changed,
            notes,
        }
    }

    /// "[notify names] changed=emitted" of the writes since the last call.
    fn effects(&self, rows: &mut Rows, member: &str, step: &str) {
        let names = self.notes.borrow().join(",");
        let emitted = self.changed.get() > 0;
        rows.push(
            member,
            &format!("{step} effects"),
            format!("[{names}] changed={emitted}"),
        );
        self.reset();
    }

    fn reset(&self) {
        self.changed.set(0);
        self.notes.borrow_mut().clear();
    }
}

/// The probe's effects row with the changed count reduced to whether it was emitted.
fn normalized(value: &str) -> String {
    let (names, counts) = value.split_once(" sync=").expect("an effects row");
    let (sync, idle) = counts.split_once(" idle=").expect("an idle count");
    let emitted = sync.parse::<u32>().unwrap() + idle.parse::<u32>().unwrap() > 0;
    format!("{names} changed={emitted}")
}

fn table() -> ProbeTable {
    let text: String = ProbeTable::parse(TABLE, KEY_FIELDS)
        .rows()
        .map(|(key, value)| {
            if key.ends_with(" effects") {
                format!("{key}|{}\n", normalized(value))
            } else {
                format!("{key}|{value}\n")
            }
        })
        .collect();
    ProbeTable::parse(&text, KEY_FIELDS)
}

fn screen(name: &str) -> GdkScreen {
    let display = GdkDisplay::new(name).unwrap();
    GdkScreen::new(&display, 0, &format!("{name}.0")).unwrap()
}

fn direction(value: StyleDirection) -> String {
    match value {
        StyleDirection::None => "0",
        StyleDirection::LeftToRight => "1",
        StyleDirection::RightToLeft => "2",
    }
    .to_owned()
}

fn hex(value: u32) -> String {
    format!("0x{value:x}")
}

fn classes(rows: &mut Rows, step: &str, context: &StyleContext) {
    rows.push("list_classes", step, list(&context.list_classes()));
}

fn regions(rows: &mut Rows, step: &str, context: &StyleContext) {
    rows.push("list_regions", step, list(&context.list_regions()));
}

fn path_text(context: &StyleContext) -> String {
    context
        .get_path()
        .map_or("null".to_owned(), |path| path.to_string())
}

#[test]
fn fresh_context_classes_and_regions_follow_gtk() {
    let table = table();
    let display_screen = screen(":gtk-k07-style-a");
    let environment = StyleEnvironment::new();
    let mut sweep = Sweep::new("StyleContext classes and regions");
    let mut rows = Rows::default();
    let ctx = Ctx::new(&display_screen, &environment);
    let c = &ctx.context;
    ctx.reset();
    rows.push("get_state", "fresh", hex(c.get_state().bits()));
    rows.push("get_direction", "fresh", direction(c.get_direction()));
    rows.push(
        "get_junction_sides",
        "fresh",
        hex(u32::from(c.get_junction_sides().bits())),
    );
    rows.push("get_scale", "fresh", c.get_scale().to_string());
    rows.push(
        "get_parent",
        "fresh",
        if c.get_parent().is_some() {
            "context"
        } else {
            "null"
        },
    );
    rows.push(
        "get_screen",
        "fresh",
        if c.get_screen().as_ref() == Some(&display_screen) {
            "default"
        } else {
            "other"
        },
    );
    rows.push(
        "get_frame_clock",
        "fresh",
        if c.get_frame_clock().is_some() {
            "clock"
        } else {
            "null"
        },
    );
    rows.push("get_path", "fresh", path_text(c));
    classes(&mut rows, "fresh", c);
    regions(&mut rows, "fresh", c);
    rows.push(
        "state_is_running",
        "fresh",
        flag(c.state_is_running(LegacyStyleState::Prelight)),
    );

    c.add_class("k07-a").unwrap();
    ctx.effects(&mut rows, "add_class", "new");
    c.add_class("k07-b").unwrap();
    c.add_class("k07-a").unwrap();
    ctx.effects(&mut rows, "add_class", "again");
    classes(&mut rows, "added", c);
    rows.push("has_class", "k07-a", flag(c.has_class("k07-a")));
    rows.push("has_class", "missing", flag(c.has_class("k07-z")));
    c.remove_class("k07-a");
    ctx.effects(&mut rows, "remove_class", "present");
    c.remove_class("k07-z");
    ctx.effects(&mut rows, "remove_class", "missing");
    classes(&mut rows, "removed", c);
    for (index, odd) in ODD_CLASSES.into_iter().enumerate() {
        let added = c.add_class(odd);
        sweep.check("add_class", odd, added.is_ok(), true);
        rows.push("has_class", &format!("odd {index}"), flag(c.has_class(odd)));
        c.remove_class(odd);
    }
    ctx.reset();

    c.add_region("row", WidgetPathRegionFlags::EVEN).unwrap();
    ctx.effects(&mut rows, "add_region", "row");
    sweep.check(
        "add_region",
        "Bad",
        c.add_region("Bad", WidgetPathRegionFlags::ODD).is_err(),
        true,
    );
    c.add_region("column-header", WidgetPathRegionFlags::ODD)
        .unwrap();
    c.add_region("row", WidgetPathRegionFlags::LAST).unwrap();
    regions(&mut rows, "added", c);
    rows.push(
        "has_region",
        "row",
        match c.has_region("row") {
            Some(flags) => format!("true {}", hex(flags.bits())),
            None => "false".to_owned(),
        },
    );
    rows.push("has_region", "Bad", flag(c.has_region("Bad").is_some()));
    c.remove_region("row");
    ctx.effects(&mut rows, "remove_region", "row");
    regions(&mut rows, "removed", c);
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &[
            "get_junction_sides",
            "list_regions",
            "has_class",
            "add_class",
            "remove_class",
            "add_region",
            "remove_region",
            "has_region",
        ],
        &[
            "get_junction_sides|top left",
            "list_regions|restored",
            "has_class|path class",
        ],
    );
    sweep.finish();
}

#[test]
fn state_direction_junction_and_scale_notify_like_gtk() {
    let table = table();
    let display_screen = screen(":gtk-k07-style-b");
    let environment = StyleEnvironment::new();
    let mut sweep = Sweep::new("StyleContext state, direction, junction, scale");
    let mut rows = Rows::default();
    let ctx = Ctx::new(&display_screen, &environment);
    let c = &ctx.context;
    ctx.reset();
    c.set_state_flags(WidgetPathState::PRELIGHT);
    rows.push("get_state", "prelight", hex(c.get_state().bits()));
    ctx.effects(&mut rows, "set_state", "prelight");
    c.set_state_flags(WidgetPathState::PRELIGHT);
    ctx.effects(&mut rows, "set_state", "same");
    c.set_state_flags(WidgetPathState::PRELIGHT.union(WidgetPathState::DIR_RTL));
    rows.push("get_direction", "state rtl", direction(c.get_direction()));
    ctx.effects(&mut rows, "set_state", "rtl flag");
    c.set_direction(StyleDirection::LeftToRight).unwrap();
    rows.push("get_state", "direction ltr", hex(c.get_state().bits()));
    rows.push(
        "get_direction",
        "direction ltr",
        direction(c.get_direction()),
    );
    ctx.effects(&mut rows, "set_direction", "ltr");
    c.set_direction(StyleDirection::LeftToRight).unwrap();
    ctx.effects(&mut rows, "set_direction", "same");
    c.set_direction(StyleDirection::None).unwrap();
    rows.push("get_state", "direction none", hex(c.get_state().bits()));
    rows.push(
        "get_direction",
        "direction none",
        direction(c.get_direction()),
    );
    ctx.effects(&mut rows, "set_direction", "none");
    c.set_state_flags(WidgetPathState::NORMAL);
    ctx.reset();

    c.set_junction_sides(StyleJunctionSides::TOP.union(StyleJunctionSides::LEFT));
    rows.push(
        "get_junction_sides",
        "top left",
        hex(u32::from(c.get_junction_sides().bits())),
    );
    ctx.effects(&mut rows, "set_junction_sides", "top left");
    c.set_junction_sides(StyleJunctionSides::TOP.union(StyleJunctionSides::LEFT));
    ctx.effects(&mut rows, "set_junction_sides", "same");
    c.set_scale(2).unwrap();
    rows.push("get_scale", "2", c.get_scale().to_string());
    ctx.effects(&mut rows, "set_scale", "2");
    c.set_scale(2).unwrap();
    ctx.effects(&mut rows, "set_scale", "same");
    for scale in [0, -1] {
        c.set_scale(scale).unwrap();
        rows.push("get_scale", &scale.to_string(), c.get_scale().to_string());
    }
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &[
            "set_state",
            "set_direction",
            "set_junction_sides",
            "set_scale",
            "get_scale",
        ],
        &["get_scale|fresh"],
    );
    sweep.finish();
}

#[test]
fn parent_screen_clock_and_path_notify_like_gtk() {
    let table = table();
    let display_screen = screen(":gtk-k07-style-c");
    let environment = StyleEnvironment::new();
    let mut sweep = Sweep::new("StyleContext parent, screen, clock, path");
    let mut rows = Rows::default();
    let ctx = Ctx::new(&display_screen, &environment);
    let c = &ctx.context;
    c.add_class("k07-b").unwrap();
    ctx.reset();
    let parent = StyleContext::new_for_screen(&display_screen, &environment).unwrap();
    c.set_parent(Some(&parent)).unwrap();
    rows.push(
        "get_parent",
        "set",
        if c.get_parent()
            .is_some_and(|found| found.id() == parent.id())
        {
            "parent"
        } else {
            "other"
        },
    );
    ctx.effects(&mut rows, "set_parent", "set");
    c.set_parent(Some(&parent)).unwrap();
    ctx.effects(&mut rows, "set_parent", "same");
    parent.add_class("k07-parent").unwrap();
    ctx.effects(&mut rows, "set_parent", "parent class");
    c.set_parent(None).unwrap();
    rows.push(
        "get_parent",
        "cleared",
        if c.get_parent().is_some() {
            "context"
        } else {
            "null"
        },
    );
    ctx.effects(&mut rows, "set_parent", "cleared");

    c.set_screen(Some(&display_screen), Some(&environment));
    ctx.effects(&mut rows, "set_screen", "same");
    c.set_screen(None, Some(&environment));
    rows.push(
        "get_screen",
        "null",
        if c.get_screen().as_ref() == Some(&display_screen) {
            "default"
        } else {
            "other"
        },
    );
    ctx.reset();

    let clock = GdkFrameClock::new();
    c.set_frame_clock(Some(&clock));
    rows.push(
        "get_frame_clock",
        "set",
        if c.get_frame_clock()
            .is_some_and(|found| found.same_object(&clock))
        {
            "clock"
        } else {
            "other"
        },
    );
    ctx.effects(&mut rows, "set_frame_clock", "set");
    c.set_frame_clock(Some(&clock));
    ctx.effects(&mut rows, "set_frame_clock", "same");
    c.set_frame_clock(None);
    rows.push(
        "get_frame_clock",
        "cleared",
        if c.get_frame_clock().is_some() {
            "clock"
        } else {
            "null"
        },
    );
    ctx.effects(&mut rows, "set_frame_clock", "cleared");

    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let path = WidgetPath::new();
    path.append_type(&types.register("GtkWindow", Some(&widget)).unwrap())
        .unwrap();
    path.append_type(&types.register("GtkLabel", Some(&widget)).unwrap())
        .unwrap();
    path.iter_add_class(-1, "k07-path").unwrap();
    c.set_path(&path).unwrap();
    rows.push("get_path", "set", path_text(c));
    rows.push("has_class", "path class", flag(c.has_class("k07-path")));
    classes(&mut rows, "path", c);
    ctx.effects(&mut rows, "set_path", "set");
    path.iter_add_class(-1, "k07-later").unwrap();
    rows.push("get_path", "after source edit", path_text(c));
    c.set_path(&path).unwrap();
    ctx.effects(&mut rows, "set_path", "again");
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &[
            "set_parent",
            "get_parent",
            "set_screen",
            "set_frame_clock",
            "get_frame_clock",
            "set_path",
            "get_path",
        ],
        &[
            "get_parent|fresh",
            "get_frame_clock|fresh",
            "get_path|fresh",
        ],
    );
    sweep.finish();
}

#[test]
fn save_restore_providers_and_animations_follow_gtk() {
    let table = table();
    let display_screen = screen(":gtk-k07-style-d");
    let environment = StyleEnvironment::new();
    let mut sweep = Sweep::new("StyleContext save, providers, animations");
    let mut rows = Rows::default();
    let ctx = Ctx::new(&display_screen, &environment);
    let c = &ctx.context;
    c.add_class("k07-b").unwrap();
    c.add_class("k07-kept").unwrap();
    c.set_state_flags(WidgetPathState::ACTIVE);
    ctx.reset();
    c.save();
    classes(&mut rows, "saved", c);
    rows.push("get_state", "saved", hex(c.get_state().bits()));
    ctx.effects(&mut rows, "save", "first");
    c.add_class("k07-temp").unwrap();
    c.set_state_flags(WidgetPathState::SELECTED);
    c.set_direction(StyleDirection::RightToLeft).unwrap();
    c.add_region("row", WidgetPathRegionFlags::ODD).unwrap();
    classes(&mut rows, "saved edit", c);
    ctx.effects(&mut rows, "save", "edits");
    c.restore().unwrap();
    classes(&mut rows, "restored", c);
    regions(&mut rows, "restored", c);
    rows.push("get_state", "restored", hex(c.get_state().bits()));
    ctx.effects(&mut rows, "restore", "paired");
    sweep.check("restore", "unpaired", c.restore().is_err(), true);
    classes(&mut rows, "unpaired", c);
    rows.push("get_state", "unpaired", hex(c.get_state().bits()));
    ctx.effects(&mut rows, "restore", "unpaired");

    let provider = CssProvider::new();
    provider
        .load_from_data(
            "label { color: #102030; }",
            STYLE_PROVIDER_PRIORITY_APPLICATION,
        )
        .unwrap();
    c.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_APPLICATION);
    ctx.effects(&mut rows, "add_provider", "new");
    c.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
    ctx.effects(&mut rows, "add_provider", "again");
    provider
        .load_from_data(
            "label { color: #203040; }",
            STYLE_PROVIDER_PRIORITY_APPLICATION,
        )
        .unwrap();
    ctx.effects(&mut rows, "load_from_data", "admitted provider");
    c.remove_css_provider(&provider);
    ctx.effects(&mut rows, "remove_provider", "admitted");
    c.remove_css_provider(&provider);
    ctx.effects(&mut rows, "remove_provider", "missing");
    c.invalidate();
    ctx.effects(&mut rows, "invalidate", "call");
    environment.reset_widgets(&display_screen);
    ctx.effects(&mut rows, "reset_widgets", "call");

    let region = StyleAnimatableRegion::new(NonZeroU64::new(1).unwrap());
    c.push_animatable_region(region);
    rows.push(
        "state_is_running",
        "after notify",
        flag(c.state_is_running(LegacyStyleState::Prelight)),
    );
    c.pop_animatable_region();
    c.cancel_animations(None);
    ctx.effects(&mut rows, "animations", "calls");
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &[
            "save",
            "restore",
            "add_provider",
            "remove_provider",
            "invalidate",
            "reset_widgets",
            "animations",
            "load_from_data",
        ],
        &[],
    );
    sweep.finish();
}
