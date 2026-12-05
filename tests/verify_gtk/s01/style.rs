//! Module: hex_toolkit.tests.verify_gtk.s01.style
//! Purpose: Sweep GtkWidget's style-updated and style-set signals and class handlers against GTK
//! 3.24: the signal steps on a mapped widget with a legacy style, the class handler and signal
//! order of one style change in every phase, and a handler that restyles during style-updated.
//! Created: 2026-11-30
//! Architecture: probes/style3.out (V/probes/gtk3-s01/style3.c, a StyleWidget subclass that
//! chains up and then logs). A style change is a CSS class toggled on the widget's context, whose
//! own provider colors each class, then 60 ms of main loop. WidgetClass overrides log the same
//! "vf:" entries; HexTk emits style-set from its style update before the class style_updated.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Log, SignalCase, check_signal};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::css::CssProvider;
use hex_toolkit::legacy_style::LegacyStyle;
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::widget::{WidgetClass, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/style3.out");
const KEY_FIELDS: usize = 2;
const CSS: &str =
    ".s01-toggle { color: #ff0000; } .s01-again { color: #00ff00; } .s01-other { color: #0000ff; }";
const TOGGLE: &str = "s01-toggle";
const FRAME: Duration = Duration::from_millis(60);
const RESTYLE_WAIT: Duration = Duration::from_millis(200);
/// style3.c counts toggles globally: its style-set steps start after the five style-updated
/// toggles, so the style-set live step removes a class the fresh widget lacks (no change).
const STYLE_SET_TOGGLES: u32 = 5;

struct StyleWidget(Log);

impl WidgetClass for StyleWidget {
    fn style_updated(&self, _widget: &WidgetState) {
        self.0.push("vf:style-updated");
    }

    fn style_set(&self, _widget: &WidgetState, previous: Option<&LegacyStyle>) {
        self.0.push(match previous {
            Some(_) => "vf:style-set(style)",
            None => "vf:style-set(null)",
        });
    }
}

/// The provider whose rules make a class toggle change the computed style.
fn styled(widget: &WidgetState) -> WidgetState {
    let provider = CssProvider::new();
    provider
        .load_from_data(CSS, STYLE_PROVIDER_PRIORITY_APPLICATION)
        .unwrap();
    widget
        .get_style_context()
        .unwrap()
        .add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_APPLICATION);
    widget.clone()
}

fn watch(widget: &WidgetState, log: &Log) {
    let sink = log.clone();
    let _ = widget.connect_style_updated(move |_| sink.push("s:style-updated"));
    let sink = log.clone();
    let _ = widget.connect_style_set(move |previous| {
        sink.push(match previous {
            Some(_) => "s:style-set(style)",
            None => "s:style-set(null)",
        })
    });
}

/// Toggles the probe's class on the widget's context and lets the style frame run.
fn change(scene: &Scene, widget: &WidgetState, toggles: &Cell<u32>) {
    if let Ok(context) = widget.get_style_context() {
        if toggles.get() % 2 == 1 {
            context.remove_class(TOGGLE);
        } else {
            let _ = context.add_class(TOGGLE);
        }
    }
    toggles.set(toggles.get() + 1);
    scene.settle_for(FRAME);
}

fn style_signal(
    scene: &Rc<Scene>,
    sweep: &mut Sweep,
    table: &ProbeTable,
    name: &'static str,
    first_toggle: u32,
) {
    let widget = styled(&WidgetState::new());
    let _placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
    let _ = widget.get_style();
    scene.settle_for(FRAME);
    let toggles = Rc::new(Cell::new(first_toggle));
    let (connect, scene_handle) = (widget.downgrade(), scene.clone());
    let trigger_widget = widget.downgrade();
    let off = widget.downgrade();
    let case = SignalCase {
        widget: widget.clone(),
        connect: Box::new(move |hook| {
            let widget = connect.upgrade()?;
            let result = if name == "style-updated" {
                widget.connect_style_updated(move |_| hook())
            } else {
                widget.connect_style_set(move |_| hook())
            };
            result.ok()
        }),
        disconnect: Rc::new(move |id| off.upgrade().is_some_and(|w| w.disconnect_style(id))),
        trigger: Box::new(move || {
            if let Some(widget) = trigger_widget.upgrade() {
                change(&scene_handle, &widget, &toggles);
            }
        }),
    };
    check_signal(sweep, table, name, &case);
}

#[test]
fn style_updated_dispatches_and_dies_with_the_widget_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Rc::new(Scene::open());
        let mut sweep = Sweep::new("style-updated signal");
        style_signal(&scene, &mut sweep, &table, "style-updated", 0);
        sweep.finish();
    });
}

#[test]
fn style_set_dispatches_and_dies_with_the_widget_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Rc::new(Scene::open());
        let mut sweep = Sweep::new("style-set signal");
        style_signal(&scene, &mut sweep, &table, "style-set", STYLE_SET_TOGGLES);
        sweep.finish();
    });
}

/// One style change of a fresh StyleWidget in a phase, plain or after get_style.
fn class_row(scene: &Scene, phase: Phase, with_style: bool) -> String {
    let log = Log::default();
    let widget = styled(&WidgetState::with_class(Rc::new(StyleWidget(log.clone()))));
    let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
    scene.settle_for(FRAME);
    if with_style && phase != Phase::Destroyed {
        let _ = widget.get_style();
    }
    watch(&widget, &log);
    log.take();
    change(scene, &widget, &Cell::new(0));
    log.take()
}

#[test]
fn style_class_handlers_run_for_a_mapped_widget_and_stop_with_it_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("style class handlers by phase");
        for phase in Phase::ALL {
            let got = class_row(&scene, phase, false);
            let want = table.want(&format!("vf|{} plain", phase.label()));
            sweep.check("plain", phase.label(), got.as_str(), want);
        }
        let got = class_row(&scene, Phase::Destroyed, true);
        sweep.check(
            "styled",
            "destroyed",
            got.as_str(),
            table.want("vf|destroyed styled"),
        );
        let log = Log::default();
        let widget = styled(&WidgetState::with_class(Rc::new(StyleWidget(log.clone()))));
        let _placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
        scene.settle_for(FRAME);
        let _ = widget.get_style();
        watch(&widget, &log);
        log.take();
        let (sink, once) = (log.clone(), Cell::new(false));
        let _ = widget.connect_style_updated(move |widget| {
            if !once.replace(true) {
                sink.push("restyle");
                let _ = widget.get_style_context().unwrap().add_class("s01-again");
            }
        });
        let _ = widget.get_style_context().unwrap().add_class("s01-other");
        scene.settle_for(RESTYLE_WAIT);
        let want = table.want("vf|restyle in handler");
        sweep.check("restyle in handler", "mapped", log.take().as_str(), want);
        sweep.finish();
    });
}
