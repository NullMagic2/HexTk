//! Module: hex_toolkit.tests.verify_gtk.s05.dnd
//! Purpose: Sweep the drag functions at their edges on a live toolkit drag of the runner's Xvfb:
//! icon setters with far hotspots, 1x1 images, unknown stock ids, parented icon widgets and a
//! repeated default icon, drag_cancel twice without iterating and drag_get_source_widget of a
//! second drag from another source, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/dnd5.out (V/probes/gtk3-s05/dnd5.c, the gtk2-r09 dndfn
//! harness; GTK's criticals tell an accepted call from a refused one). Every case begins its
//! own drag from a mapped source in a fresh scene and cancels it; source and destination never
//! leave the test, and nothing is dragged to or from another application.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_s04_support::Closer;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions, GdkDragContext};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::IconFactories;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::selection_data::SharedTargetList;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{
    Label, WidgetDragError, WidgetState, drag_cancel, drag_get_source_widget,
    drag_set_icon_default, drag_set_icon_pixbuf, drag_set_icon_stock, drag_set_icon_surface,
    drag_set_icon_widget,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/dnd5.out");
const ORIGIN: i32 = 5;
const SETTLE_AFTER_PLACE: Duration = Duration::from_millis(50);
/// The probe's spin after a cancel; the grab release goes through the worker (k10).
const SETTLE_AFTER_CANCEL: Duration = Duration::from_millis(300);

fn pixels(side: u32) -> Arc<ImagePixels> {
    let surface = CpuSurface::new(
        PixelDimensions::new(side, side).unwrap(),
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

struct Stage {
    scene: Scene,
    _closer: Closer,
    first: Label,
    second: Label,
    window: hex_toolkit::window::Window,
    log: Log,
}

impl Stage {
    fn open() -> Self {
        let scene = Scene::open();
        let closer = Closer::new(&scene);
        let window = scene.window();
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let first = Label::new("source");
        let second = Label::new("second");
        for label in [&first, &second] {
            label.widget().show().unwrap();
            column
                .pack_start(OwnedWidget::new(label.clone()), false, false, 0)
                .unwrap();
        }
        column.widget().show().unwrap();
        window
            .set_child(Some(&OwnedWidget::new(column.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(scene.settle_until(|| second.widget().get_mapped()));
        scene.settle_for(SETTLE_AFTER_PLACE);
        let log: Log = Rc::default();
        let sink = log.clone();
        first
            .widget()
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
        first
            .widget()
            .connect_drag_end(move |_| sink.borrow_mut().push("drag-end".into()))
            .unwrap();
        Self {
            scene,
            _closer: closer,
            first,
            second,
            window,
            log,
        }
    }

    fn begin(&self, source: &WidgetState) -> GdkDragContext {
        let targets = SharedTargetList::new(&[]);
        targets.add_text_targets(2, None).unwrap();
        let context = wait(
            &self.scene,
            source.drag_begin_with_coordinates(
                Some(&targets),
                GdkDragActions::new([GdkDragAction::Copy]),
                1,
                None,
                ORIGIN,
                ORIGIN,
            ),
        )
        .expect("a drag from a mapped source");
        self.scene.settle_for(SETTLE_AFTER_PLACE);
        context.native().clone()
    }

    fn end(&self, context: &GdkDragContext) {
        let _ = wait(&self.scene, drag_cancel(context));
        self.scene.settle_for(SETTLE_AFTER_CANCEL);
        self.window.widget().destroy();
        self.scene.settle_for(SETTLE_AFTER_CANCEL);
    }
}

fn verdict(result: &Result<(), WidgetDragError>) -> &'static str {
    if result.is_ok() { "ok" } else { "refused" }
}

#[test]
fn drag_icon_setters_take_edge_icons_and_hotspots_on_a_live_drag_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("drag icon edges");
        let mut check = |case: &str, got: String| {
            let key = format!("edge|{case}");
            sweep.check(&key, "probe", got, table.want(&key).to_owned());
        };
        let cases = [
            "pixbuf far hotspot",
            "pixbuf 1x1",
            "stock unknown",
            "surface 1x1 far offset",
            "default twice",
            "widget far hotspot",
        ];
        for case in cases {
            let stage = Stage::open();
            let context = stage.begin(&stage.first.widget());
            let scene = &stage.scene;
            let got = match case {
                "pixbuf far hotspot" => verdict(&wait(
                    scene,
                    drag_set_icon_pixbuf(&context, pixels(4), (1000, -1000)),
                ))
                .to_owned(),
                "pixbuf 1x1" => verdict(&wait(
                    scene,
                    drag_set_icon_pixbuf(&context, pixels(1), (0, 0)),
                ))
                .to_owned(),
                "stock unknown" => {
                    let factories = IconFactories::new();
                    verdict(&wait(
                        scene,
                        drag_set_icon_stock(&context, "s05-nostock", &factories, None, (0, 0)),
                    ))
                    .to_owned()
                }
                "surface 1x1 far offset" => {
                    let surface = CpuSurface::new(
                        PixelDimensions::new(1, 1).unwrap(),
                        RgbaPixel::TRANSPARENT,
                    )
                    .unwrap();
                    verdict(&wait(
                        scene,
                        drag_set_icon_surface(&context, &surface, (5000.0, -5000.0)),
                    ))
                    .to_owned()
                }
                "default twice" => {
                    let first = wait(scene, drag_set_icon_default(&context, None));
                    let second = wait(scene, drag_set_icon_default(&context, None));
                    verdict(&first.and(second)).to_owned()
                }
                _ => {
                    let label = OwnedWidget::new(Label::new("icon"));
                    let result = wait(scene, drag_set_icon_widget(&context, &label, (-1000, 1000)));
                    let parent = if label.widget_state().container_parent().is_some() {
                        "set"
                    } else {
                        "null"
                    };
                    format!("{}|parent={parent}", verdict(&result))
                }
            };
            check(case, got);
            stage.end(&context);
        }
        sweep.finish();
    });
}

#[test]
fn drag_cancel_twice_emits_one_failure_and_one_end_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("drag cancel and source edges");
        let stage = Stage::open();
        let context = stage.begin(&stage.first.widget());
        take(&stage.log);
        let first = wait(&stage.scene, drag_cancel(&context));
        let second = wait(&stage.scene, drag_cancel(&context));
        stage.scene.settle_for(SETTLE_AFTER_CANCEL);
        let _ = (first, second);
        sweep.check(
            "edge|cancel twice",
            "probe",
            format!("ok|{}", take(&stage.log)),
            table.want("edge|cancel twice").to_owned(),
        );
        stage.window.widget().destroy();
        stage.scene.settle_for(SETTLE_AFTER_CANCEL);
        sweep.finish();
    });
}

#[test]
fn a_second_drag_from_another_source_keeps_each_contexts_source_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("second drag source");
        let stage = Stage::open();
        let one = stage.begin(&stage.first.widget());
        let two = stage.begin(&stage.second.widget());
        let name = |context: &GdkDragContext, own: &Label, tag: &str| match drag_get_source_widget(
            context,
        ) {
            None => "null".to_owned(),
            Some(found) if crate::fixture::same_widget(&found.widget_state(), &own.widget()) => {
                tag.to_owned()
            }
            Some(_) => "other".to_owned(),
        };
        let got = format!(
            "ok|first={}|second={}",
            name(&one, &stage.first, "src"),
            name(&two, &stage.second, "src2")
        );
        sweep.check(
            "edge|second drag source",
            "probe",
            got,
            table.want("edge|second drag source").to_owned(),
        );
        let _ = wait(&stage.scene, drag_cancel(&two));
        stage.end(&one);
        sweep.finish();
    });
}
