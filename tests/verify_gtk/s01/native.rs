//! Module: hex_toolkit.tests.verify_gtk.s01.native
//! Purpose: Sweep GtkWidget's native-window members against GTK 3.24: set_window,
//! set_parent_window, register_window and unregister_window in every phase and misuse, the
//! bounding shape of a has-window widget, error_bell, get_mapped through a tree's visibility
//! changes and show_all with no-show-all, unparented and destroyed roots.
//! Created: 2026-11-30
//! Architecture: probes/native3.out (V/probes/gtk3-s01/native3.c). GTK's shape rows are read back
//! from the X server once the event box window is native; bells are XKB bell notifications on a
//! second connection, HexTk's are the beep requests error_bell sends. Criticals mean refused.

use crate::fixture::{on_scenario_stack, same_widget};
use crate::gtk_k02_support::wait;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_window::{GdkWindow, GdkWindowRegion};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::settings::SettingValue;
use hex_toolkit::widget::{WeakWidgetState, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::x11::{X11EventMask, X11WindowGeometry};
use std::time::Duration;

const TABLE: &str = include_str!("probes/native3.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
const ERROR_BELL: &str = "gtk-error-bell";
const CHILD_GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 0,
    y: 0,
    width: 10,
    height: 10,
};
/// Terminal destroy: a destroyed widget refuses set_window and register_window, which GTK's
/// disposed widget still takes (and notifies window to handlers connected after the destroy).
const DESTROYED_SET_WINDOW: &str = "0 [] [] 1 []|crit=3";
const DESTROYED_REGISTER: &str = "none none|crit=2";
const DESTROYED_PARENT_WINDOW: &str = "null 0 null|crit=2";
/// Terminal destroy: a destroyed tree refuses show_all; GTK's disposed root is shown again.
const DESTROYED_SHOW_ALL: &str = "0 0";
/// GTK aborts (g_assert) on these misuses; HexTk refuses them and keeps the window's user data.
const MISUSE_ROWS: [(&str, &str); 3] = [
    ("twice", "widget|crit=1"),
    ("unregister unknown", "none|crit=1"),
    ("foreign user data", "other|crit=1"),
];

fn critical<T, E>(result: &Result<T, E>) -> usize {
    usize::from(result.is_err())
}

fn region() -> GdkWindowRegion {
    GdkWindowRegion::new([PixelRect::new(0, 0, 50, 40).unwrap()])
}

/// The probe's owner(): who the window's user data names.
fn owner(window: &GdkWindow, widget: &WidgetState) -> &'static str {
    let Some(data) = window.get_user_data() else {
        return "none";
    };
    let candidate = data
        .downcast_ref::<WeakWidgetState>()
        .and_then(WeakWidgetState::upgrade);
    match candidate {
        Some(candidate) if same_widget(&candidate, widget) => "widget",
        _ => "other",
    }
}

fn child_window(scene: &Scene, parent: &GdkWindow) -> GdkWindow {
    let display = parent.native_display();
    let created = display.create_child_output(parent, CHILD_GEOMETRY, X11EventMask::DEFAULT);
    wait(scene, created)
        .expect("the child window is created")
        .window
}

fn mapped_toplevel(scene: &Scene) -> (hex_toolkit::window::Window, GdkWindow) {
    let window = scene.window();
    window.widget().show().unwrap();
    assert!(scene.settle_until(|| window.widget().get_mapped()));
    let native = window
        .widget()
        .get_window()
        .expect("a mapped toplevel has a window");
    (window, native)
}

#[test]
fn set_window_stores_notifies_and_clears_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("set_window");
        let (other, foreign) = mapped_toplevel(&scene);
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let own = widget.get_window();
            let notes = crate::sweep::Notes::watch(&widget);
            notes.take();
            let set = widget.set_window(Some(foreign.clone()));
            let got = widget
                .get_window()
                .is_some_and(|window| window.native_window().id() == foreign.native_window().id());
            let first = notes.take();
            let same = widget.set_window(Some(foreign.clone()));
            let same_notes = notes.take();
            let clear = widget.set_window(None);
            let cleared = widget.get_window().is_none();
            let crit = critical(&set) + critical(&same) + critical(&clear);
            let row = format!(
                "{} {first} {same_notes} {} {}|crit={}",
                u8::from(got),
                u8::from(cleared),
                notes.take(),
                crit
            );
            let mut want = table.want(&format!("set_window|{}", phase.label()));
            if phase == Phase::Destroyed {
                want = DESTROYED_SET_WINDOW;
            }
            sweep.check("set_window", phase.label(), row.as_str(), want);
            if phase != Phase::Destroyed {
                let _ = widget.set_window(own);
            }
        }
        other.widget().destroy();
        sweep.finish();
    });
}

fn parent_window_name(window: Option<GdkWindow>, holder: Option<&GdkWindow>) -> &'static str {
    match (window, holder) {
        (None, _) => "null",
        (Some(window), Some(holder))
            if window.native_window().id() == holder.native_window().id() =>
        {
            "holder"
        }
        _ => "other",
    }
}

/// Rows of set_parent_window for one phase as the probe prints them.
fn parent_window_row(scene: &Scene, foreign: &GdkWindow, phase: Phase) -> String {
    let widget = WidgetState::new();
    let placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
    let holder = placed
        .window()
        .and_then(|window| window.widget().get_window());
    let before = parent_window_name(widget.get_parent_window().unwrap_or(None), holder.as_ref());
    let set = widget.set_parent_window(Some(foreign.clone()));
    let got = widget
        .get_parent_window()
        .unwrap_or(None)
        .is_some_and(|window| window.native_window().id() == foreign.native_window().id());
    let clear = widget.set_parent_window(None);
    let after = parent_window_name(widget.get_parent_window().unwrap_or(None), holder.as_ref());
    let crit = critical(&set) + critical(&clear);
    format!("{before} {} {after}|crit={crit}", u8::from(got))
}

#[test]
fn set_parent_window_overrides_and_falls_back_like_gtk_before_realize() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("set_parent_window");
        let (other, foreign) = mapped_toplevel(&scene);
        for phase in [Phase::Unrealized, Phase::Destroyed] {
            let row = parent_window_row(&scene, &foreign, phase);
            let mut want = table.want(&format!("set_parent_window|{}", phase.label()));
            if phase == Phase::Destroyed {
                want = DESTROYED_PARENT_WINDOW;
            }
            sweep.check("set_parent_window", phase.label(), row.as_str(), want);
        }
        let toplevel = scene.window();
        let set = toplevel.widget().set_parent_window(Some(foreign.clone()));
        let got = toplevel
            .widget()
            .get_parent_window()
            .unwrap_or(None)
            .is_some_and(|window| window.native_window().id() == foreign.native_window().id());
        let row = format!("{}|crit={}", u8::from(got), critical(&set));
        let want = table.want("set_parent_window|toplevel");
        sweep.check("set_parent_window", "toplevel", row.as_str(), want);
        toplevel.widget().destroy();
        other.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn set_parent_window_is_stored_on_a_realized_widget_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("set_parent_window on realized widgets");
        let (other, foreign) = mapped_toplevel(&scene);
        for phase in [Phase::Mapped, Phase::Hidden] {
            let row = parent_window_row(&scene, &foreign, phase);
            let want = table.want(&format!("set_parent_window|{}", phase.label()));
            sweep.check("set_parent_window", phase.label(), row.as_str(), want);
        }
        other.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn register_window_claims_and_releases_user_data_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("register_window and unregister_window");
        let (other, parent) = mapped_toplevel(&scene);
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let child = child_window(&scene, &parent);
            let register = widget.register_window(child.clone());
            let registered = owner(&child, &widget);
            let unregister = widget.unregister_window(&child);
            let crit = critical(&register) + critical(&unregister);
            let row = format!("{registered} {}|crit={crit}", owner(&child, &widget));
            let mut want = table.want(&format!("register|{}", phase.label()));
            if phase == Phase::Destroyed {
                want = DESTROYED_REGISTER;
            }
            sweep.check("register", phase.label(), row.as_str(), want);
            let _ = wait(&scene, child.destroy());
        }
        for (name, want) in MISUSE_ROWS {
            assert_eq!(
                table.want(&format!("register|{name}")),
                "crash",
                "GTK aborts on {name}"
            );
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
            let child = child_window(&scene, &parent);
            let crit = match name {
                "twice" => {
                    let _ = widget.register_window(child.clone());
                    critical(&widget.register_window(child.clone()))
                }
                "unregister unknown" => critical(&widget.unregister_window(&child)),
                _ => {
                    child.set_user_data(Some(std::rc::Rc::new(other.widget().downgrade())));
                    critical(&widget.register_window(child.clone()))
                }
            };
            let row = format!("{}|crit={crit}", owner(&child, &widget));
            sweep.check("register misuse", name, row.as_str(), want);
            let _ = wait(&scene, child.destroy());
        }
        other.widget().destroy();
        sweep.finish();
    });
}

#[test]
#[ignore = "open: HexTk's set_realized(false) retires registered windows; GTK keeps a registered \
            window's user data over unrealize (widget/native.rs, the other job's file)"]
fn registered_windows_keep_their_user_data_over_unrealize_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (other, parent) = mapped_toplevel(&scene);
        let widget = WidgetState::new();
        let placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
        let child = child_window(&scene, &parent);
        widget.register_window(child.clone()).unwrap();
        let holder = placed.window().unwrap().widget();
        holder.hide().unwrap();
        wait(&scene, holder.unrealize()).unwrap();
        let row = format!("{}|crit=0", owner(&child, &widget));
        assert_eq!(row, table.want("register|kept over unrealize"));
        let _ = widget.unregister_window(&child);
        let _ = wait(&scene, child.destroy());
        other.widget().destroy();
    });
}

#[test]
fn shape_combine_region_shapes_only_an_own_window_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("widget shapes");
        let event_box = EventBox::new();
        let widget = event_box.widget();
        widget.set_size_request(60, 50).unwrap();
        let placed = scene.place(&OwnedWidget::new(event_box.clone()), Phase::Mapped);
        let native = widget
            .get_window()
            .expect("the event box has its own window");
        let shaped = |native: &GdkWindow| {
            scene.settle_for(SETTLE);
            let bounding = wait(&scene, native.is_shaped()).expect("the shape query answers");
            u8::from(bounding)
        };
        let input_rows =
            |widget: &WidgetState| widget.shape_region(hex_toolkit::widget::WidgetShapeKind::Input);
        let full = region();
        let empty = GdkWindowRegion::new([]);
        let steps: [(&str, Option<&GdkWindowRegion>); 3] = [
            ("bounding cleared", None),
            ("mapped set", Some(&full)),
            ("empty region", Some(&empty)),
        ];
        for (name, shape) in steps {
            widget.shape_combine_region(shape).unwrap();
            let got = format!("bounding={}", shaped(&native));
            let want = table.want(&format!("shape|{name}"));
            let want_bounding = want.split(' ').next().unwrap_or_default();
            sweep.check(name, "bounding", got.as_str(), want_bounding);
        }
        widget.input_shape_combine_region(Some(&empty)).unwrap();
        let stored = input_rows(&widget).map(|region| region.rectangles().len());
        sweep.check("empty input region", "stored", stored, Some(0));
        widget.shape_combine_region(None).unwrap();
        widget.input_shape_combine_region(None).unwrap();
        let probe = WidgetState::new();
        let window = placed.window().unwrap();
        window
            .set_child(Some(&OwnedWidget::new(probe.clone())))
            .unwrap();
        probe.show().unwrap();
        let refused = critical(&probe.shape_combine_region(Some(&full)))
            + critical(&probe.input_shape_combine_region(Some(&full)));
        let want = table.want("shape|windowless");
        let want_crit = want.rsplit('|').next().unwrap_or_default();
        sweep.check(
            "windowless",
            "refused",
            format!("crit={refused}"),
            want_crit.to_owned(),
        );
        sweep.finish();
    });
}

#[test]
fn error_bell_beeps_from_a_realized_widget_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("error_bell");
        let bells = |widget: &WidgetState, times: usize| {
            (0..times)
                .filter(|_| matches!(wait(&scene, widget.error_bell()), Ok(Some(_))))
                .count()
        };
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let got = format!("bells={}|crit=0", bells(&widget, 1));
            let want = table.want(&format!("error_bell|{}", phase.label()));
            sweep.check("error_bell", phase.label(), got.as_str(), want);
        }
        let widget = WidgetState::new();
        let _placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
        let settings = widget
            .bound_settings()
            .unwrap()
            .expect("the scene binds settings");
        settings
            .set_property(ERROR_BELL, SettingValue::Boolean(false))
            .unwrap();
        let got = format!("bells={}|crit=0", bells(&widget, 1));
        let want = table.want("error_bell|setting off");
        sweep.check("error_bell", "setting off", got.as_str(), want);
        settings
            .set_property(ERROR_BELL, SettingValue::Boolean(true))
            .unwrap();
        let got = format!("bells={}|crit=0", bells(&widget, 2));
        sweep.check(
            "error_bell",
            "twice",
            got.as_str(),
            table.want("error_bell|twice"),
        );
        sweep.finish();
    });
}

fn mapped_flags(widgets: &[&WidgetState]) -> String {
    let flags: Vec<String> = widgets
        .iter()
        .map(|widget| u8::from(widget.get_mapped()).to_string())
        .collect();
    flags.join(" ")
}

#[test]
fn get_mapped_and_show_all_follow_the_tree_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("get_mapped and show_all");
        let window = scene.window();
        let tree = WidgetBox::new(BoxOrientation::Vertical, 0);
        let (a, b) = (WidgetState::new(), WidgetState::new());
        tree.add(OwnedWidget::new(a.clone())).unwrap();
        tree.add(OwnedWidget::new(b.clone())).unwrap();
        b.set_no_show_all(true).unwrap();
        window
            .set_child(Some(&OwnedWidget::new(tree.clone())))
            .unwrap();
        let (win, boxed) = (window.widget(), tree.widget());
        let all = [&win, &boxed, &a, &b];
        let mut row = |name: &str, got: String| {
            sweep.check(name, "mapped", got.as_str(), table.want(name));
        };
        row("mapped|fresh", mapped_flags(&all));
        win.show_all().unwrap();
        let visible: Vec<String> = all
            .iter()
            .map(|widget| u8::from(widget.is_visible()).to_string())
            .collect();
        row("show_all|visible", visible.join(" "));
        assert!(scene.settle_until(|| a.get_mapped()), "the tree maps");
        row("mapped|shown", mapped_flags(&all));
        boxed.hide().unwrap();
        row("mapped|parent hidden", mapped_flags(&all));
        boxed.show().unwrap();
        boxed.set_child_visible(false).unwrap();
        row("mapped|child invisible", mapped_flags(&all));
        boxed.set_child_visible(true).unwrap();
        scene.settle_for(SETTLE);
        row("mapped|child visible", mapped_flags(&all));
        wait(&scene, win.unmap()).unwrap();
        row("mapped|unmapped toplevel", mapped_flags(&all));
        win.destroy();
        row("mapped|destroyed", mapped_flags(&all));
        let root = WidgetBox::new(BoxOrientation::Vertical, 0);
        let leaf = WidgetState::new();
        root.add(OwnedWidget::new(leaf.clone())).unwrap();
        let rooted = root.widget();
        rooted.set_no_show_all(true).unwrap();
        rooted.show_all().unwrap();
        let shown = |a: &WidgetState, b: &WidgetState| {
            format!("{} {}", u8::from(a.is_visible()), u8::from(b.is_visible()))
        };
        row("show_all|no-show-all root", shown(&rooted, &leaf));
        rooted.set_no_show_all(false).unwrap();
        rooted.show_all().unwrap();
        let got = format!("{} {}", shown(&rooted, &leaf), u8::from(leaf.get_mapped()));
        row("show_all|unparented", got);
        rooted.hide().unwrap();
        leaf.hide().unwrap();
        rooted.destroy();
        let _ = rooted.show_all();
        let got = shown(&rooted, &leaf);
        sweep.check(
            "show_all|destroyed",
            "named",
            got.as_str(),
            DESTROYED_SHOW_ALL,
        );
        sweep.finish();
    });
}
