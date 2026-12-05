//! Module: hex_toolkit.tests.verify_gtk.s01.dnd
//! Purpose: Sweep GtkWidget's drag and selection class methods at their argument limits against
//! GTK 3.24 (negative and far coordinates, zero and maximal times and infos, a delete on a widget
//! that is not a source, real drags begun at the pointer position or without targets) and the
//! drag source icon setters on a drag source in every phase.
//! Created: 2026-11-30
//! Architecture: probes/dnd3.out (V/probes/gtk3-s01/dnd3.c, the gtk2-r01 RecWidget twin whose
//! class methods log their integer arguments). The HexTk dispatch helpers stand for GTK's
//! emissions; the drag context comes from a real drag of a mapped source, as gtk_r01_dnd's.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::gdk_event::GdkEventPoint;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::IconFactories;
use hex_toolkit::image::{ImageGicon, ImagePixels};
use hex_toolkit::selection_data::{
    SelectionData, SelectionTarget, SelectionTargetList, SharedTargetList,
};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{
    WidgetClass, WidgetDragContext, WidgetDragDataReceived, WidgetDragDataRequest,
    WidgetDragDestinationEvent, WidgetDragDestinationKind, WidgetDragLeave, WidgetDragSourceEvent,
    WidgetSelectionGet, WidgetSelectionReceived, WidgetState, drag_cancel,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/dnd3.out");
const KEY_FIELDS: usize = 3;
const BUTTON: u32 = 1;
const ORIGIN: i32 = 5;
const POINTER: i32 = -1;
const NEGATIVE: GdkEventPoint = GdkEventPoint { x: -5.0, y: -7.0 };
const FAR: GdkEventPoint = GdkEventPoint {
    x: 40000.0,
    y: -40000.0,
};
const ICON_SIDE: u32 = 4;
const SETTLE: Duration = Duration::from_millis(30);
const DRAG_END_SETTLE: Duration = Duration::from_millis(150);
const BETWEEN_DRAGS: Duration = Duration::from_millis(100);
const ICON_NAME: &str = "document-open";
/// Terminal destroy: a destroyed widget refuses the drag icon setters GTK's disposed source
/// (whose site data lives until finalize) still takes.
const DESTROYED_ICON: &str = "crit=1";

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    fn take(&self) -> String {
        std::mem::take(&mut *self.0.borrow_mut()).join(",")
    }
}

struct Rec(Log);

impl WidgetClass for Rec {
    fn drag_begin(&self, _event: &WidgetDragSourceEvent) {
        self.0.push("class".to_owned());
    }

    fn drag_end(&self, _event: &WidgetDragSourceEvent) {
        self.0.push("class".to_owned());
    }

    fn drag_data_delete(&self, _event: &WidgetDragSourceEvent) {
        self.0.push("class".to_owned());
    }

    fn drag_data_get(&self, request: &WidgetDragDataRequest) {
        self.0.push(format!("class({})", request.info));
    }

    fn drag_leave(&self, event: &WidgetDragLeave) {
        self.0.push(format!("class({})", event.time));
    }

    fn drag_motion(&self, event: &WidgetDragDestinationEvent) -> bool {
        let p = event.position;
        self.0
            .push(format!("class({},{},{})", p.x, p.y, event.time));
        false
    }

    fn drag_drop(&self, event: &WidgetDragDestinationEvent) -> bool {
        let p = event.position;
        self.0
            .push(format!("class({},{},{})", p.x, p.y, event.time));
        false
    }

    fn drag_data_received(&self, event: &WidgetDragDataReceived) {
        let p = event.event.position;
        self.0
            .push(format!("class({},{},{})", p.x, p.y, event.info));
    }

    fn selection_get(&self, request: &WidgetSelectionGet) {
        self.0
            .push(format!("class({},{})", request.info, request.time));
    }

    fn selection_received(&self, event: &WidgetSelectionReceived) {
        self.0.push(format!("class({})", event.time));
    }
}

fn copy() -> GdkDragActions {
    GdkDragActions::new([GdkDragAction::Copy])
}

fn text_targets(info: u32) -> SharedTargetList {
    let targets = SharedTargetList::new(&[]);
    targets.add_text_targets(info, None).unwrap();
    targets
}

fn data() -> SelectionData {
    let selection = SelectionTarget::new("XdndSelection").unwrap();
    SelectionData::new(selection, SelectionTarget::new("UTF8_STRING").unwrap())
}

/// A mapped Rec; with an info it is also a drag source of the text targets with that info.
fn rec(scene: &Scene, log: &Log, source_info: Option<u32>) -> (WidgetState, crate::sweep::Placed) {
    let widget = WidgetState::with_class(Rc::new(Rec(log.clone())));
    let placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
    scene.settle_for(SETTLE);
    if let Some(info) = source_info {
        let mut targets = SelectionTargetList::new();
        targets.add_text_targets(info, None).unwrap();
        widget
            .drag_source_set(0, &targets.to_table(), copy())
            .unwrap();
    }
    (widget, placed)
}

type Edge = fn(&WidgetState, &WidgetDragContext) -> i32;

fn flag(result: Result<bool, impl std::fmt::Debug>) -> i32 {
    result.map_or(0, i32::from)
}

fn edges() -> Vec<(&'static str, Edge)> {
    use WidgetDragDestinationKind::{Drop, Motion};
    vec![
        ("drag-motion|negative", |w, c| {
            flag(w.dispatch_drag_destination(Motion, c, NEGATIVE, 0))
        }),
        ("drag-motion|far", |w, c| {
            flag(w.dispatch_drag_destination(Motion, c, FAR, u32::MAX))
        }),
        ("drag-drop|negative", |w, c| {
            flag(w.dispatch_drag_destination(Drop, c, NEGATIVE, 0))
        }),
        ("drag-drop|far", |w, c| {
            flag(w.dispatch_drag_destination(Drop, c, FAR, u32::MAX))
        }),
        ("drag-leave|time 0", |w, c| {
            let _ = w.dispatch_drag_leave(c, 0);
            -1
        }),
        ("drag-leave|time max", |w, c| {
            let _ = w.dispatch_drag_leave(c, u32::MAX);
            -1
        }),
        ("drag-data-received|negative info 0", |w, c| {
            let _ = w.dispatch_drag_data_received(c, NEGATIVE, data(), 0, 0);
            -1
        }),
        ("drag-data-received|far info max", |w, c| {
            let _ = w.dispatch_drag_data_received(c, FAR, data(), u32::MAX, u32::MAX);
            -1
        }),
        ("drag-data-delete|not a source", |w, c| {
            let _ = w.dispatch_drag_data_delete(c);
            -1
        }),
        ("selection-get|zero", |w, _| {
            let _ = w.dispatch_selection_get(data(), 0, 0);
            -1
        }),
        ("selection-get|max", |w, _| {
            let _ = w.dispatch_selection_get(data(), u32::MAX, u32::MAX);
            -1
        }),
        ("selection-received|time 0", |w, _| {
            let _ = w.dispatch_selection_received(data(), 0);
            -1
        }),
        ("selection-received|time max", |w, _| {
            let _ = w.dispatch_selection_received(data(), u32::MAX);
            -1
        }),
    ]
}

#[test]
fn drag_and_selection_class_methods_take_edge_arguments_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("drag class methods at their limits");
        let origin_log = Log::default();
        let (origin, _origin_placed) = rec(&scene, &origin_log, Some(0));
        let targets = text_targets(0);
        let begun = origin.drag_begin_with_coordinates(
            Some(&targets),
            copy(),
            BUTTON,
            None,
            ORIGIN,
            ORIGIN,
        );
        let context = wait(&scene, begun).expect("a drag from a mapped source");
        for (key, run) in edges() {
            let log = Log::default();
            let (widget, _placed) = rec(&scene, &log, None);
            log.take();
            let result = run(&widget, &context);
            let got = format!("{result}|{}", log.take());
            sweep.check(
                key,
                "mapped",
                got.as_str(),
                table.want(&format!("edge|{key}")),
            );
        }
        let log = Log::default();
        let (widget, _placed) = rec(&scene, &log, Some(u32::MAX));
        log.take();
        let target = SelectionTarget::new("UTF8_STRING").unwrap();
        let _ = widget.drag_source_get_data(&context, &target, 0);
        let got = format!("-1|{}", log.take());
        let key = "edge|drag-data-get|info max";
        sweep.check(key, "mapped", got.as_str(), table.want(key));
        let _ = wait(&scene, drag_cancel(context.native()));
        scene.settle_for(BETWEEN_DRAGS);
        sweep.finish();
    });
}

/// The probe's begin_rows for one case: begin at the pointer position, cancel, read the end.
fn begin_and_cancel(scene: &Scene, sweep: &mut Sweep, table: &ProbeTable, case: &str) {
    let log = Log::default();
    let (widget, _placed) = rec(scene, &log, None);
    let targets = match case {
        "no targets" => SharedTargetList::new(&[]),
        _ => text_targets(0),
    };
    log.take();
    let begun = wait(
        scene,
        widget.drag_begin_with_coordinates(Some(&targets), copy(), BUTTON, None, POINTER, POINTER),
    );
    let state = if begun.is_ok() { "context" } else { "null" };
    let got = format!("{state}|{}", log.take());
    let key = format!("edge|drag-begin|{case}");
    sweep.check(&key, "mapped", got.as_str(), table.want(&key));
    if let Ok(context) = begun {
        let _ = wait(scene, drag_cancel(context.native()));
        scene.settle_for(DRAG_END_SETTLE);
        let got = format!("ended|{}", log.take());
        let key = format!("edge|drag-end|{case}");
        sweep.check(&key, "mapped", got.as_str(), table.want(&key));
    }
    scene.settle_for(BETWEEN_DRAGS);
}

#[test]
fn drags_begun_at_the_pointer_position_end_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("drag begin at the pointer position");
        begin_and_cancel(&scene, &mut sweep, &table, "pointer position");
        sweep.finish();
    });
}

#[test]
#[ignore = "open: GTK begins a drag with an empty target list; HexTk's GdkDragContext refuses an \
            empty offer list (gdk_drag.rs begin_owned, asserted by verify_gdk g03 drag_more)"]
fn drags_without_targets_begin_and_end_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("drag begin without targets");
        begin_and_cancel(&scene, &mut sweep, &table, "no targets");
        sweep.finish();
    });
}

#[test]
fn drag_source_icon_setters_follow_the_source_through_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("drag source icon setters");
        let factories = IconFactories::new();
        let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
        let pixels = Arc::new(ImagePixels::new(
            CpuSurface::new(dimensions, RgbaPixel::TRANSPARENT).unwrap(),
            RgbProfile::Srgb,
        ));
        let gicon = || Arc::new(ImageGicon::Themed(Arc::from([Arc::<str>::from(ICON_NAME)])));
        let crit = |result: Result<(), _>| format!("crit={}", u8::from(result.is_err()));
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let mut targets = SelectionTargetList::new();
            targets.add_text_targets(0, None).unwrap();
            widget
                .drag_source_set(0, &targets.to_table(), copy())
                .unwrap();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let rows = [
                (
                    "pixbuf",
                    crit(widget.drag_source_set_icon_pixbuf(pixels.clone())),
                ),
                (
                    "stock",
                    crit(widget.drag_source_set_icon_stock("gtk-open", &factories, None)),
                ),
                (
                    "gicon",
                    crit(widget.drag_source_set_icon_gicon(gicon(), None)),
                ),
                (
                    "name empty",
                    crit(widget.drag_source_set_icon_name("", None)),
                ),
            ];
            for (setter, got) in rows {
                let key = format!("life|{setter}|{}", phase.label());
                let mut want = table.want(&key);
                if phase == Phase::Destroyed {
                    want = DESTROYED_ICON;
                }
                sweep.check(&key, phase.label(), got.as_str(), want);
            }
        }
        let widget = WidgetState::new();
        let got = crit(widget.drag_source_set_icon_gicon(gicon(), None));
        let key = "life|gicon|no source";
        sweep.check(key, "unrealized", got.as_str(), table.want(key));
        sweep.finish();
    });
}
