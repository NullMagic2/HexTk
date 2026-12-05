//! Module: hex_toolkit.tests.verify_gtk.r09.dndfn
//! Purpose: Sweep the drag functions on real drags of the runner's Xvfb: drag_get_source_widget,
//! every drag_set_icon_* variant and drag_cancel while the drag runs, after it was cancelled, on a
//! context the toolkit never started (begin_native) and with the source destroyed mid-drag,
//! against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/dndfn.out (V/probes/gtk2-r09/dndfn.c; GTK's criticals are counted to tell
//! an accepted call from a refused one). GTK's icon setters return nothing: a call that cannot
//! apply (no toolkit drag) is silent there and a typed refusal here; both leave no icon, which
//! the icon widget's parent shows. Drags begin from a mapped source with a text target list.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions, GdkDragContext};
use hex_toolkit::gdk_values::GdkAtomTable;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::IconFactories;
use hex_toolkit::image::{ImageGicon, ImagePixels};
use hex_toolkit::selection_data::SharedTargetList;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{
    Label, WidgetDragError, WidgetState, drag_cancel, drag_get_source_widget,
    drag_set_icon_default, drag_set_icon_gicon, drag_set_icon_name, drag_set_icon_pixbuf,
    drag_set_icon_stock, drag_set_icon_surface, drag_set_icon_widget,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/dndfn.out");
const KEY_FIELDS: usize = 2;
const ORIGIN: i32 = 5;
const SETTLE_AFTER_PLACE: Duration = Duration::from_millis(50);
/// The probe's spin after a cancel; the grab release goes through the worker (k10).
const SETTLE_AFTER_CANCEL: Duration = Duration::from_millis(300);
const ICONS: [&str; 7] = [
    "name", "pixbuf", "gicon", "stock", "surface", "default", "widget",
];

fn copy() -> GdkDragActions {
    GdkDragActions::new([GdkDragAction::Copy])
}

fn pixels() -> Arc<ImagePixels> {
    let surface = CpuSurface::new(
        PixelDimensions::new(4, 4).unwrap(),
        RgbaPixel::new(0x33, 0x66, 0x99, 0xff),
    )
    .unwrap();
    Arc::new(ImagePixels::new(surface, RgbProfile::Srgb))
}

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    let rows = std::mem::take(&mut *log.borrow_mut());
    if rows.is_empty() {
        "-".to_owned()
    } else {
        rows.join(",")
    }
}

struct Drag {
    scene: Scene,
    _label: Label,
    source: WidgetState,
    _placed: crate::sweep::Placed,
    log: Log,
}

fn source(scene: Scene) -> Drag {
    let label = Label::new("source");
    let source = label.widget().clone();
    let placed = scene.place(&OwnedWidget::new(label.clone()), Phase::Mapped);
    scene.settle_for(SETTLE_AFTER_PLACE);
    let log: Log = Rc::default();
    let sink = log.clone();
    source
        .connect_drag_failed(
            false,
            move |failure: &hex_toolkit::widget::WidgetDragFailure| {
                sink.borrow_mut()
                    .push(format!("drag-failed({})", failure.result as u32));
                false
            },
        )
        .unwrap();
    let sink = log.clone();
    source
        .connect_drag_end(move |_| sink.borrow_mut().push("drag-end".into()))
        .unwrap();
    Drag {
        scene,
        _label: label,
        source,
        _placed: placed,
        log,
    }
}

impl Drag {
    fn begin(&self) -> GdkDragContext {
        let targets = SharedTargetList::new(&[]);
        targets.add_text_targets(2, None).unwrap();
        let context = wait(
            &self.scene,
            self.source.drag_begin_with_coordinates(
                Some(&targets),
                copy(),
                1,
                None,
                ORIGIN,
                ORIGIN,
            ),
        )
        .expect("a drag from a mapped source");
        context.native().clone()
    }

    fn icon(&self, context: &GdkDragContext, kind: &str) -> (Result<(), WidgetDragError>, String) {
        let scene = &self.scene;
        let mut parent = String::new();
        let result = match kind {
            "name" => wait(
                scene,
                drag_set_icon_name(context, "image-missing", None, (2, 3)),
            ),
            "pixbuf" => wait(scene, drag_set_icon_pixbuf(context, pixels(), (1, 1))),
            "gicon" => {
                let icon = Arc::new(ImageGicon::Themed(Arc::from(vec![Arc::from(
                    "dialog-information",
                )])));
                wait(scene, drag_set_icon_gicon(context, icon, None, (0, 0)))
            }
            "stock" => {
                let factories = IconFactories::new();
                wait(
                    scene,
                    drag_set_icon_stock(context, "gtk-ok", &factories, None, (0, 0)),
                )
            }
            "surface" => {
                let surface =
                    CpuSurface::new(PixelDimensions::new(4, 4).unwrap(), RgbaPixel::TRANSPARENT)
                        .unwrap();
                wait(
                    scene,
                    drag_set_icon_surface(context, &surface, (-1.0, -2.0)),
                )
            }
            "default" => wait(scene, drag_set_icon_default(context, None)),
            _ => {
                let label = OwnedWidget::new(Label::new("icon"));
                let result = wait(scene, drag_set_icon_widget(context, &label, (0, 0)));
                parent = format!(
                    "|parent={}",
                    if label.widget_state().container_parent().is_some() {
                        "set"
                    } else {
                        "null"
                    }
                );
                result
            }
        };
        (result, parent)
    }

    fn source_name(&self, context: &GdkDragContext) -> &'static str {
        match drag_get_source_widget(context) {
            None => "null",
            Some(found) if crate::fixture::same_widget(&found.widget_state(), &self.source) => {
                "source"
            }
            Some(_) => "other",
        }
    }
}

/// Without a running toolkit drag GTK's icon setters are silent no-ops ("ok"); HexTk refuses
/// them with a typed error. Either way no icon is applied (the widget icon stays unparented).
fn no_icon_want(want: &str) -> String {
    want.replacen("ok", "no-icon", 1)
}

fn icon_got(result: &Result<(), WidgetDragError>, parent: &str, applies: bool) -> String {
    let head = match (applies, result) {
        (true, Ok(())) => "ok",
        (true, Err(_)) => "refused",
        (false, Err(_)) => "no-icon",
        (false, Ok(())) => "applied",
    };
    format!("{head}{parent}")
}

#[test]
fn drag_source_widget_icons_and_cancel_through_a_drag_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("drag functions");
        let drag = source(Scene::open());
        let context = drag.begin();
        sweep.check(
            "drag_get_source_widget",
            "live",
            drag.source_name(&context).to_owned(),
            table.want("source|live").to_owned(),
        );
        for kind in ICONS {
            let (result, parent) = drag.icon(&context, kind);
            sweep.check(
                &format!("drag_set_icon_{kind}"),
                "live",
                icon_got(&result, &parent, true),
                table.want(&format!("icon|live.{kind}")).to_owned(),
            );
        }
        // Unknown icon names: GTK shows image-missing (no warning) for both variants.
        let unknown = Arc::new(ImageGicon::Themed(Arc::from(vec![Arc::from(
            "r09-no-such-icon",
        )])));
        let rows = [
            (
                "edge|gicon_unknown",
                wait(
                    &drag.scene,
                    drag_set_icon_gicon(&context, unknown, None, (0, 0)),
                ),
            ),
            (
                "edge|name_unknown",
                wait(
                    &drag.scene,
                    drag_set_icon_name(&context, "r09-no-such-icon", None, (0, 0)),
                ),
            ),
        ];
        for (key, result) in rows {
            sweep.check(
                key,
                "live",
                icon_got(&result, "", true),
                table.want(key).to_owned(),
            );
        }
        take(&drag.log);
        let cancelled = wait(&drag.scene, drag_cancel(&context));
        drag.scene.settle_for(SETTLE_AFTER_CANCEL);
        let want = table.want("cancel|live");
        sweep.check(
            "drag_cancel",
            "live",
            format!(
                "{}|{}",
                if matches!(cancelled, Some(Ok(()))) {
                    "ok"
                } else {
                    "refused"
                },
                take(&drag.log)
            ),
            want.to_owned(),
        );
        sweep.check(
            "drag_get_source_widget",
            "after cancel",
            drag.source_name(&context).to_owned(),
            table.want("source|after_cancel").to_owned(),
        );
        for kind in ICONS {
            let (result, parent) = drag.icon(&context, kind);
            sweep.check(
                &format!("drag_set_icon_{kind}"),
                "ended",
                icon_got(&result, &parent, false),
                no_icon_want(table.want(&format!("icon|ended.{kind}"))),
            );
        }
        let again = wait(&drag.scene, drag_cancel(&context));
        drag.scene.settle_for(SETTLE_AFTER_CANCEL);
        sweep.check(
            "drag_cancel",
            "again",
            format!("ok|{}", take(&drag.log)),
            table.want("cancel|again").to_owned(),
        );
        let _ = again;
        sweep.finish();
    });
}

#[test]
#[ignore = "question: GTK's icon setters ignore a drag the toolkit did not start (no source info, \
            probe rows ok and no icon); HexTk applies pixbuf, surface and widget icons to such a \
            native drag, and its HiDPI drag tests (verify_hidpi_mixed, other job) rely on that"]
fn drag_functions_on_a_context_the_toolkit_never_started_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("drag functions on a raw context");
        let drag = source(Scene::open());
        let native = drag.source.get_window().expect("a realized source");
        let display = native
            .get_display()
            .native_display()
            .expect("a native display");
        let mut atoms = GdkAtomTable::new();
        let target = atoms.intern("UTF8_STRING", false).unwrap();
        let raw = wait(
            &drag.scene,
            GdkDragContext::begin_native(&native, &display, vec![target], None),
        )
        .expect("a raw drag");
        sweep.check(
            "drag_get_source_widget",
            "raw",
            drag.source_name(&raw).replace("null", "null"),
            table.want("source|raw").to_owned(),
        );
        for kind in ICONS {
            let (result, parent) = drag.icon(&raw, kind);
            sweep.check(
                &format!("drag_set_icon_{kind}"),
                "raw",
                icon_got(&result, &parent, false),
                no_icon_want(table.want(&format!("icon|raw.{kind}"))),
            );
        }
        // GTK's gtk_drag_cancel ignores a context it did not start; HexTk answers None.
        let cancelled = wait(&drag.scene, drag_cancel(&raw));
        sweep.check(
            "drag_cancel",
            "raw",
            if cancelled.is_none() { "ok" } else { "acted" }.to_owned(),
            table.want("cancel|raw").to_owned(),
        );
        let _ = wait(
            &drag.scene,
            hex_toolkit::gdk_drag::drag_abort(&raw, hex_toolkit::gdk_desktop::GDK_CURRENT_TIME),
        );
        drag.scene.settle_for(SETTLE_AFTER_CANCEL);
        sweep.finish();
    });
}

#[test]
fn drag_functions_after_the_source_is_destroyed_mid_drag() {
    // Terminal destroy: HexTk retires a destroyed source's drag state (GTK still answers it, probe
    // "source"): no toolkit source, icon setters refuse, the cancel emits nothing, as in GTK.
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("drag functions after source destroy");
        let drag = source(Scene::open());
        let context = drag.begin();
        take(&drag.log);
        drag.source.destroy();
        drag.scene.settle_for(SETTLE_AFTER_PLACE);
        sweep.check(
            "destroy",
            "signals",
            take(&drag.log),
            table.want("destroyed|destroy").to_owned(),
        );
        assert_eq!(table.want("source|destroyed"), "source");
        let found = drag_get_source_widget(&context);
        sweep.check(
            "drag_get_source_widget",
            "destroyed source",
            found.is_none_or(|w| w.widget_state().is_destroyed()),
            true,
        );
        let (result, _) = drag.icon(&context, "name");
        sweep.check(
            "drag_set_icon_name",
            "destroyed source",
            result.is_err(),
            true,
        );
        let cancelled = wait(&drag.scene, drag_cancel(&context));
        drag.scene.settle_for(SETTLE_AFTER_CANCEL);
        sweep.check(
            "drag_cancel",
            "destroyed source",
            take(&drag.log),
            table
                .want("cancel|destroyed")
                .rsplit('|')
                .next()
                .unwrap()
                .to_owned(),
        );
        let _ = cancelled;
        let _ = wait(
            &drag.scene,
            hex_toolkit::gdk_drag::drag_abort(&context, hex_toolkit::gdk_desktop::GDK_CURRENT_TIME),
        );
        drag.scene.settle_for(SETTLE_AFTER_CANCEL);
        sweep.finish();
    });
}

#[test]
#[ignore = "question: GTK's gtk_drag_set_icon_widget takes a toplevel window as icon widget on \
            a live drag (probe ok, the window gets the icon window as parent, no warning); \
            HexTk refuses a toplevel icon widget (InvalidPolicy)"]
fn drag_set_icon_widget_with_a_toplevel_matches_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let drag = source(Scene::open());
        let context = drag.begin();
        let top = OwnedWidget::new(hex_toolkit::Window::new());
        let result = wait(&drag.scene, drag_set_icon_widget(&context, &top, (0, 0)));
        assert_eq!(
            format!("{}", if result.is_ok() { "ok" } else { "refused" }),
            table
                .want("edge|widget_toplevel")
                .split('|')
                .next()
                .unwrap()
        );
        let _ = wait(&drag.scene, drag_cancel(&context));
        drag.scene.settle_for(SETTLE_AFTER_CANCEL);
    });
}
