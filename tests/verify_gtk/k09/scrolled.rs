//! Module: hex_toolkit.tests.verify_gtk.k09.scrolled
//! Purpose: Sweep GtkScrolledWindow, GtkViewport and their GtkScrollable members, properties,
//! signals, guarded inputs and constructors in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/scrolled.out (V/probes/gtk-k09/scrolled.c). Each row
//! builds a fresh empty scrolled window (or viewport), places it in the phase and logs notify
//! names. GTK's disposed scrolled window and viewport keep taking writes; terminal destroy
//! refuses them (named rows below). GTK aborts on removing a stranger from a scrolled window.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Hook, Log, SignalCase, check_signal, destroyed_or, refused};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::range::RangeAction;
use hex_toolkit::scrolled_window::{
    ScrolledWindow, ScrolledWindowEdge, ScrolledWindowPlacement, ScrolledWindowPolicies,
    ScrolledWindowPolicy, ScrolledWindowProperty, ScrolledWindowScrollRequest, ScrolledWindowValue,
};
use hex_toolkit::viewport::{Scrollable, Viewport, ViewportScrollPolicy, ViewportValue};
use hex_toolkit::widget::WidgetFocusDirection;
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/scrolled.out");
const SW_PROPS: [&str; 15] = [
    "hadjustment",
    "vadjustment",
    "hscrollbar-policy",
    "vscrollbar-policy",
    "window-placement",
    "window-placement-set",
    "shadow-type",
    "min-content-width",
    "min-content-height",
    "max-content-width",
    "max-content-height",
    "kinetic-scrolling",
    "overlay-scrolling",
    "propagate-natural-width",
    "propagate-natural-height",
];
const VP_PROPS: [&str; 5] = [
    "shadow-type",
    "hadjustment",
    "vadjustment",
    "hscroll-policy",
    "vscroll-policy",
];
const SW_DEFAULT: &str = "1 1 0 0 -1 -1 -1 -1 0 0 1 1 1 | null|[]";
/// GTK's disposed scrolled window and viewport keep taking writes and children; terminal
/// destroy refuses them and the destroyed widget keeps its last state.
const DESTROYED_ROWS: [(&str, &str); 26] = [
    ("sw|set_policy", SW_DEFAULT),
    ("sw|set_placement", SW_DEFAULT),
    ("sw|unset_placement", SW_DEFAULT),
    ("sw|set_shadow_type", SW_DEFAULT),
    ("sw|set_min_content_width", SW_DEFAULT),
    ("sw|set_min_content_height", SW_DEFAULT),
    ("sw|set_max_content_width", SW_DEFAULT),
    ("sw|set_max_content_height", SW_DEFAULT),
    ("sw|set_propagate_natural_width", SW_DEFAULT),
    ("sw|set_propagate_natural_height", SW_DEFAULT),
    ("sw|set_kinetic_scrolling", SW_DEFAULT),
    ("sw|set_capture_button_press", SW_DEFAULT),
    ("sw|set_overlay_scrolling", SW_DEFAULT),
    ("sw|set_hadjustment", "other bar|[]"),
    ("sw|set_vadjustment", "other bar|[]"),
    ("sw|set_hadjustment null", "adj same 0 0|[]"),
    // GTK's disposed window drops its scrollbars (NULL); HexTk's accessors keep returning
    // the destroyed, unparented scrollbars.
    ("sw|get_scrollbars", "bar bar outside h|[]"),
    ("sw|add", SW_DEFAULT),
    ("sw|add_with_viewport", SW_DEFAULT),
    (
        "sw|add scrollable",
        "1 1 0 0 -1 -1 -1 -1 0 0 1 1 1 | null own|[]",
    ),
    ("vp|set_shadow_type", "1 0 0 adj adj|[]"),
    ("vp|set_hscroll_policy", "1 0 0 adj adj|[]"),
    ("vp|set_vscroll_policy", "1 0 0 adj adj|[]"),
    ("vp|set_hadjustment", "other 1 0 0 adj adj|[]"),
    ("vp|set_vadjustment", "other 1 0 0 adj adj|[]"),
    ("vp|set_hadjustment null", "adj same|[]"),
];
/// A destroyed viewport keeps its adjustments (GTK's disposed one drops them).
const DESTROYED_VIEWPORT: [(&str, &str); 1] = [("vp|getters", "1 0 0 adj adj|[]")];

fn policy_code(p: ScrolledWindowPolicy) -> i32 {
    match p {
        ScrolledWindowPolicy::Always => 0,
        ScrolledWindowPolicy::Automatic => 1,
        ScrolledWindowPolicy::Never => 2,
        ScrolledWindowPolicy::External => 3,
    }
}

fn placement_code(p: ScrolledWindowPlacement) -> i32 {
    match p {
        ScrolledWindowPlacement::TopLeft => 0,
        ScrolledWindowPlacement::BottomLeft => 1,
        ScrolledWindowPlacement::TopRight => 2,
        ScrolledWindowPlacement::BottomRight => 3,
    }
}

fn shadow_code(s: FrameShadowType) -> i32 {
    match s {
        FrameShadowType::None => 0,
        FrameShadowType::In => 1,
        FrameShadowType::Out => 2,
        FrameShadowType::EtchedIn => 3,
        FrameShadowType::EtchedOut => 4,
    }
}

fn child_name(sw: &ScrolledWindow) -> String {
    match sw.child() {
        None => "null".to_owned(),
        Some(child) => match child.downcast_ref::<Viewport>() {
            Some(vp) => format!(
                "viewport({})",
                wname(vp.child().map(|c| c.widget_state()).as_ref())
            ),
            None => child.widget_state().get_name().to_string(),
        },
    }
}

fn sw_state(sw: &ScrolledWindow) -> String {
    let p = sw.policies();
    format!(
        "{} {} {} {} {} {} {} {} {} {} {} {} {} | {}",
        policy_code(p.horizontal),
        policy_code(p.vertical),
        placement_code(sw.placement()),
        shadow_code(sw.shadow_type()),
        sw.min_content_width(),
        sw.min_content_height(),
        sw.max_content_width(),
        sw.max_content_height(),
        b01(sw.propagate_natural_width()),
        b01(sw.propagate_natural_height()),
        b01(sw.get_kinetic_scrolling()),
        b01(sw.get_capture_button_press()),
        b01(sw.get_overlay_scrolling()),
        child_name(sw)
    )
}

fn scroll_policy(p: ViewportScrollPolicy) -> i32 {
    i32::from(p == ViewportScrollPolicy::Natural)
}

fn vp_state(vp: &Viewport) -> String {
    format!(
        "{} {} {} adj adj",
        shadow_code(vp.shadow_type()),
        scroll_policy(vp.scroll_policy(WidgetLayoutAxis::Horizontal)),
        scroll_policy(vp.scroll_policy(WidgetLayoutAxis::Vertical))
    )
}

fn adjustment() -> Adjustment {
    Adjustment::new(1.0, 0.0, 10.0, 1.0, 2.0, 3.0).unwrap()
}

fn named_viewport() -> (Viewport, OwnedWidget) {
    let vp = Viewport::new(None, None);
    vp.widget().set_name(Some("vp")).unwrap();
    vp.widget().show().unwrap();
    let owned = OwnedWidget::new(vp.clone());
    (vp, owned)
}

type SwMember = fn(&ScrolledWindow, &Log) -> String;

fn sw_members() -> Vec<(&'static str, SwMember)> {
    vec![
        ("set_policy", |sw, _| {
            let p = ScrolledWindowPolicies {
                horizontal: ScrolledWindowPolicy::Always,
                vertical: ScrolledWindowPolicy::Never,
            };
            let _ = sw.set_policies(p);
            let _ = sw.set_policies(p);
            sw_state(sw)
        }),
        ("set_placement", |sw, _| {
            let _ = sw.set_placement(ScrolledWindowPlacement::TopRight);
            let _ = sw.set_placement(ScrolledWindowPlacement::TopRight);
            sw_state(sw)
        }),
        ("unset_placement", |sw, log| {
            let _ = sw.set_placement(ScrolledWindowPlacement::BottomLeft);
            log.take();
            let _ = sw.unset_placement();
            sw_state(sw)
        }),
        ("set_shadow_type", |sw, _| {
            let _ = sw.set_shadow_type(FrameShadowType::In);
            let _ = sw.set_shadow_type(FrameShadowType::In);
            sw_state(sw)
        }),
        ("set_min_content_width", |sw, _| {
            let _ = sw.set_min_content_width(50);
            let _ = sw.set_min_content_width(50);
            sw_state(sw)
        }),
        ("set_min_content_height", |sw, _| {
            let _ = sw.set_min_content_height(40);
            let _ = sw.set_min_content_height(40);
            sw_state(sw)
        }),
        ("set_max_content_width", |sw, _| {
            let _ = sw.set_max_content_width(100);
            let _ = sw.set_max_content_width(100);
            sw_state(sw)
        }),
        ("set_max_content_height", |sw, _| {
            let _ = sw.set_max_content_height(90);
            let _ = sw.set_max_content_height(90);
            sw_state(sw)
        }),
        ("set_propagate_natural_width", |sw, _| {
            let _ = sw.set_propagate_natural_width(true);
            let _ = sw.set_propagate_natural_width(true);
            sw_state(sw)
        }),
        ("set_propagate_natural_height", |sw, _| {
            let _ = sw.set_propagate_natural_height(true);
            let _ = sw.set_propagate_natural_height(true);
            sw_state(sw)
        }),
        ("set_kinetic_scrolling", |sw, _| {
            let _ = sw.set_kinetic_scrolling(false);
            let _ = sw.set_kinetic_scrolling(false);
            sw_state(sw)
        }),
        ("set_capture_button_press", |sw, _| {
            sw.set_capture_button_press(false);
            sw.set_capture_button_press(false);
            sw_state(sw)
        }),
        ("set_overlay_scrolling", |sw, _| {
            let _ = sw.set_overlay_scrolling(false);
            let _ = sw.set_overlay_scrolling(false);
            sw_state(sw)
        }),
        ("set_hadjustment", |sw, _| {
            let a = adjustment();
            let _ = sw.set_hadjustment(Some(a.clone()));
            let set = if sw.hadjustment().same_owner(&a) {
                "set"
            } else {
                "other"
            };
            let bar = sw.hscrollbar().adjustment().same_owner(&sw.hadjustment());
            format!("{set} {}", if bar { "bar" } else { "nobar" })
        }),
        ("set_vadjustment", |sw, _| {
            let a = adjustment();
            let _ = sw.set_vadjustment(Some(a.clone()));
            let set = if sw.vadjustment().same_owner(&a) {
                "set"
            } else {
                "other"
            };
            let bar = sw.vscrollbar().adjustment().same_owner(&sw.vadjustment());
            format!("{set} {}", if bar { "bar" } else { "nobar" })
        }),
        ("set_hadjustment null", |sw, _| {
            let before = sw.hadjustment();
            let _ = sw.set_hadjustment(None);
            let a = sw.hadjustment();
            let same = if a.same_owner(&before) { "same" } else { "new" };
            format!("adj {same} {:.0} {:.0}", a.get_upper(), a.get_page_size())
        }),
        ("get_scrollbars", |sw, _| {
            let h = sw.hscrollbar();
            let inside = h
                .widget()
                .container_parent()
                .and_then(|p| p.owned_body())
                .is_some_and(|p| p.downcast_ref::<ScrolledWindow>().is_some());
            let horizontal =
                h.range().get_orientation() == hex_toolkit::box_layout::BoxOrientation::Horizontal;
            format!(
                "bar bar {} {}",
                if inside { "inside" } else { "outside" },
                if horizontal { "h" } else { "v" }
            )
        }),
        ("add", |sw, log| {
            let _ = sw.add(kid("a", log));
            sw_state(sw)
        }),
        ("add_with_viewport", |sw, log| {
            let _ = sw.add_with_viewport(kid("a", log));
            sw_state(sw)
        }),
        ("add scrollable", |sw, _| {
            let (vp, owned) = named_viewport();
            let _ = sw.add(owned);
            let shared = vp.hadjustment().same_owner(&sw.hadjustment());
            format!("{} {}", sw_state(sw), if shared { "shared" } else { "own" })
        }),
        ("remove", |sw, log| {
            let (vp, owned) = named_viewport();
            let _ = sw.add(owned.clone());
            log.take();
            let _ = sw.remove(&owned);
            let parent = vp.widget().container_parent();
            format!(
                "{} {}",
                sw_state(sw),
                if parent.is_some() {
                    "parented"
                } else {
                    "orphan"
                }
            )
        }),
        ("getters", |sw, _| sw_state(sw)),
    ]
}

type VpMember = fn(&Viewport) -> String;

fn vp_members() -> Vec<(&'static str, VpMember)> {
    vec![
        ("set_shadow_type", |vp| {
            let _ = vp.set_shadow_type(FrameShadowType::None);
            let _ = vp.set_shadow_type(FrameShadowType::None);
            vp_state(vp)
        }),
        ("set_hscroll_policy", |vp| {
            let axis = WidgetLayoutAxis::Horizontal;
            let _ = vp.set_scroll_policy(axis, ViewportScrollPolicy::Natural);
            let _ = vp.set_scroll_policy(axis, ViewportScrollPolicy::Natural);
            vp_state(vp)
        }),
        ("set_vscroll_policy", |vp| {
            let axis = WidgetLayoutAxis::Vertical;
            let _ = vp.set_scroll_policy(axis, ViewportScrollPolicy::Natural);
            let _ = vp.set_scroll_policy(axis, ViewportScrollPolicy::Natural);
            vp_state(vp)
        }),
        ("set_hadjustment", |vp| {
            let a = adjustment();
            let _ = vp.set_hadjustment(Some(a.clone()));
            let _ = vp.set_hadjustment(Some(a.clone()));
            let set = if vp.hadjustment().same_owner(&a) {
                "set"
            } else {
                "other"
            };
            format!("{set} {}", vp_state(vp))
        }),
        ("set_vadjustment", |vp| {
            let a = adjustment();
            let _ = vp.set_vadjustment(Some(a.clone()));
            let _ = vp.set_vadjustment(Some(a.clone()));
            let set = if vp.vadjustment().same_owner(&a) {
                "set"
            } else {
                "other"
            };
            format!("{set} {}", vp_state(vp))
        }),
        ("set_hadjustment null", |vp| {
            let before = vp.hadjustment();
            let _ = vp.set_hadjustment(None);
            let same = if vp.hadjustment().same_owner(&before) {
                "same"
            } else {
                "new"
            };
            format!("adj {same}")
        }),
        ("get_border", |vp| {
            // gtk_scrollable_get_border leaves the caller's border untouched when it has none.
            match Scrollable::scroll_border(vp) {
                Some(b) => format!("1 {},{},{},{}", b.left, b.right, b.top, b.bottom),
                None => "0 9,9,9,9".to_owned(),
            }
        }),
        ("getters", |vp| vp_state(vp)),
    ]
}

#[test]
fn scrolled_window_members_act_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("scrolled window members");
        for phase in Phase::ALL {
            for (name, run) in sw_members() {
                let log = Log::default();
                let sw = ScrolledWindow::new().unwrap();
                let owned = OwnedWidget::new(sw.clone());
                let _placed = scene.place(&owned, phase);
                watch(&sw.widget(), &SW_PROPS, &log);
                log.take();
                let got = format!("{}|{}", run(&sw, &log), log.take());
                let gtk = table.want(&format!("sw.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, &format!("sw|{name}"), gtk)
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn viewport_and_scrollable_members_act_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("viewport members");
        for phase in Phase::ALL {
            for (name, run) in vp_members() {
                let log = Log::default();
                let vp = Viewport::new(None, None);
                let owned = OwnedWidget::new(vp.clone());
                let _placed = scene.place(&owned, phase);
                watch(&vp.widget(), &VP_PROPS, &log);
                log.take();
                let got = format!("{}|{}", run(&vp), log.take());
                let gtk = table.want(&format!("vp.{}|{name}", phase.label()));
                let key = format!("vp|{name}");
                let want = if phase == Phase::Destroyed {
                    let kept = destroyed_or(&DESTROYED_VIEWPORT, &key, gtk);
                    destroyed_or(&DESTROYED_ROWS, &key, kept)
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn sw_show(sw: &ScrolledWindow, name: &str) -> String {
    let nick = |p: ScrolledWindowPolicy| {
        ["always", "automatic", "never", "external"][policy_code(p) as usize]
    };
    match name {
        "hscrollbar-policy" => nick(sw.policies().horizontal).to_owned(),
        "vscrollbar-policy" => nick(sw.policies().vertical).to_owned(),
        "window-placement" => ["top-left", "bottom-left", "top-right", "bottom-right"]
            [placement_code(sw.placement()) as usize]
            .to_owned(),
        "window-placement-set" => "true".to_owned(),
        "shadow-type" => ["none", "in", "out", "etched-in", "etched-out"]
            [shadow_code(sw.shadow_type()) as usize]
            .to_owned(),
        "min-content-width" => sw.min_content_width().to_string(),
        "min-content-height" => sw.min_content_height().to_string(),
        "max-content-width" => sw.max_content_width().to_string(),
        "max-content-height" => sw.max_content_height().to_string(),
        "kinetic-scrolling" => sw.get_kinetic_scrolling().to_string(),
        "overlay-scrolling" => sw.get_overlay_scrolling().to_string(),
        "propagate-natural-width" => sw.propagate_natural_width().to_string(),
        _ => sw.propagate_natural_height().to_string(),
    }
}

fn sw_write(sw: &ScrolledWindow, name: &str) {
    use ScrolledWindowProperty as P;
    use ScrolledWindowValue as V;
    let (property, value) = match name {
        "hscrollbar-policy" => (P::HorizontalPolicy, V::Policy(ScrolledWindowPolicy::Never)),
        "vscrollbar-policy" => (P::VerticalPolicy, V::Policy(ScrolledWindowPolicy::Always)),
        "window-placement" => (
            P::Placement,
            V::Placement(ScrolledWindowPlacement::BottomRight),
        ),
        "window-placement-set" => (P::PlacementSet, V::Boolean(false)),
        "shadow-type" => (P::ShadowType, V::Shadow(FrameShadowType::EtchedIn)),
        "min-content-width" => (P::MinimumContentWidth, V::ContentSize(30)),
        "min-content-height" => (P::MinimumContentHeight, V::ContentSize(20)),
        "max-content-width" => (P::MaximumContentWidth, V::ContentSize(70)),
        "max-content-height" => (P::MaximumContentHeight, V::ContentSize(60)),
        "kinetic-scrolling" => (P::KineticScrolling, V::Boolean(false)),
        "overlay-scrolling" => (P::OverlayScrolling, V::Boolean(false)),
        "propagate-natural-width" => (P::PropagateNaturalWidth, V::Boolean(true)),
        _ => (P::PropagateNaturalHeight, V::Boolean(true)),
    };
    let _ = sw.set_property(property, value);
}

#[test]
fn scrolled_window_and_viewport_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("scrolled window properties");
        for phase in Phase::ALL {
            for name in &SW_PROPS[2..] {
                let log = Log::default();
                let sw = ScrolledWindow::new().unwrap();
                let owned = OwnedWidget::new(sw.clone());
                let _placed = scene.place(&owned, phase);
                watch(&sw.widget(), &SW_PROPS, &log);
                log.take();
                let default = sw_show(&sw, name);
                sw_write(&sw, name);
                let first = log.take();
                sw_write(&sw, name);
                let got = format!("{default}|{}|{first}|{}", sw_show(&sw, name), log.take());
                let gtk = table.want(&format!("sw.{}|prop:{name}", phase.label()));
                let refused = refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
            for name in ["shadow-type", "hscroll-policy", "vscroll-policy"] {
                let log = Log::default();
                let vp = Viewport::new(None, None);
                let owned = OwnedWidget::new(vp.clone());
                let _placed = scene.place(&owned, phase);
                watch(&vp.widget(), &VP_PROPS, &log);
                log.take();
                let show = |vp: &Viewport| match name {
                    "shadow-type" => ["none", "in", "out", "etched-in", "etched-out"]
                        [shadow_code(vp.shadow_type()) as usize]
                        .to_owned(),
                    "hscroll-policy" => ["minimum", "natural"]
                        [scroll_policy(vp.scroll_policy(WidgetLayoutAxis::Horizontal)) as usize]
                        .to_owned(),
                    _ => ["minimum", "natural"]
                        [scroll_policy(vp.scroll_policy(WidgetLayoutAxis::Vertical)) as usize]
                        .to_owned(),
                };
                let write = |vp: &Viewport| {
                    let _ = vp.set_property(match name {
                        "shadow-type" => ViewportValue::ShadowType(FrameShadowType::Out),
                        "hscroll-policy" => {
                            ViewportValue::HscrollPolicy(ViewportScrollPolicy::Natural)
                        }
                        _ => ViewportValue::VscrollPolicy(ViewportScrollPolicy::Natural),
                    });
                };
                let default = show(&vp);
                write(&vp);
                let first = log.take();
                write(&vp);
                let got = format!("{default}|{}|{first}|{}", show(&vp), log.take());
                let gtk = table.want(&format!("vp.{}|prop:{name}", phase.label()));
                let refused = refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn sw_case(sw: &ScrolledWindow, name: &str) -> SignalCase {
    let (p, q, r) = (sw.clone(), sw.clone(), sw.clone());
    let kind = name.to_owned();
    let trigger_kind = name.to_owned();
    SignalCase {
        widget: sw.widget(),
        connect: Box::new(move |hook: Hook| {
            Some(match kind.as_str() {
                "edge-overshot" => p.connect_edge_overshot(move |_| hook()),
                "edge-reached" => p.connect_edge_reached(move |_| hook()),
                "move-focus-out" => p.connect_move_focus_out(move |_| hook()),
                _ => p.connect_scroll_child(move |_| {
                    hook();
                    false
                }),
            })
        }),
        disconnect: Rc::new(move |id| {
            q.disconnect_edge_overshot(id)
                || q.disconnect_edge_reached(id)
                || q.disconnect_move_focus_out(id)
                || q.disconnect_scroll_child(id)
        }),
        trigger: Box::new(move || match trigger_kind.as_str() {
            "edge-overshot" => r.emit_edge_overshot(ScrolledWindowEdge::Top),
            "edge-reached" => {
                let v = r.vadjustment();
                let target = if v.get_value() == 0.0 { 90.0 } else { 0.0 };
                let _ = v.set_value(target);
            }
            "move-focus-out" => {
                let _ = r.move_focus_out(WidgetFocusDirection::TabForward);
            }
            _ => {
                let _ = r.scroll_child(ScrolledWindowScrollRequest {
                    scroll: RangeAction::StepDown,
                    horizontal: false,
                });
            }
        }),
    }
}

#[test]
fn scrolled_window_signals_return_dispatch_and_die_with_the_window_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("scrolled window signals");
        for name in [
            "edge-overshot",
            "edge-reached",
            "move-focus-out",
            "scroll-child",
        ] {
            let sw = ScrolledWindow::new().unwrap();
            let owned = OwnedWidget::new(sw.clone());
            let _placed = scene.place(&owned, Phase::Mapped);
            let v = Adjustment::new(0.0, 0.0, 100.0, 5.0, 20.0, 10.0).unwrap();
            let _ = sw.set_vadjustment(Some(v));
            check_signal(&mut sweep, &table, name, &sw_case(&sw, name));
        }
        let sw = ScrolledWindow::new().unwrap();
        let owned = OwnedWidget::new(sw.clone());
        let _placed = scene.place(&owned, Phase::Mapped);
        let v = Adjustment::new(0.0, 0.0, 100.0, 5.0, 20.0, 10.0).unwrap();
        let _ = sw.set_vadjustment(Some(v.clone()));
        let emits = [
            ("scroll-child step down", RangeAction::StepDown, false),
            ("scroll-child page down", RangeAction::PageDown, false),
            ("scroll-child end", RangeAction::End, false),
            ("scroll-child step up horizontal", RangeAction::StepUp, true),
            ("scroll-child start", RangeAction::Start, false),
        ];
        for (name, scroll, horizontal) in emits {
            let r = sw
                .scroll_child(ScrolledWindowScrollRequest { scroll, horizontal })
                .unwrap_or(false);
            let got = format!("{} {:.0}", i32::from(r), v.get_value());
            sweep.check(
                name,
                "emit",
                got.as_str(),
                table.want(&format!("emit|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn scrolled_window_inputs_at_their_limits_and_constructors_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("scrolled window limits");
        let log = Log::default();
        let sw = ScrolledWindow::new().unwrap();
        let _owned = OwnedWidget::new(sw.clone());
        watch(&sw.widget(), &SW_PROPS, &log);
        let _ = sw.set_max_content_width(100);
        log.take();
        let mut row = |name: &str, got: String| {
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let _ = sw.set_min_content_width(200);
        row("min above max", format!("{}|{}", sw_state(&sw), log.take()));
        let _ = sw.set_max_content_width(10);
        row("max below min", format!("{}|{}", sw_state(&sw), log.take()));
        // GTK stores a negative minimum other than -1 without a warning (see the ignored test
        // below); HexTk refuses it, so the later rows keep -1 where GTK prints -5.
        let _ = sw.set_min_content_height(-5);
        log.take();
        let mut kept = |name: &str, got: String| {
            let want = table
                .want(&format!("boundary|{name}"))
                .replace(" -5 ", " -1 ");
            sweep.check(name, "boundary", got.as_str(), want.as_str());
        };
        let _ = sw.set_min_content_width(-1);
        kept("min width -1", format!("{}|{}", sw_state(&sw), log.take()));
        let external = ScrolledWindowPolicies {
            horizontal: ScrolledWindowPolicy::External,
            vertical: ScrolledWindowPolicy::External,
        };
        let _ = sw.set_policies(external);
        kept(
            "policy external",
            format!("{}|{}", sw_state(&sw), log.take()),
        );
        let _ = sw.add(kid("a", &log));
        log.take();
        let refused = sw.add(kid("b", &log)).is_err();
        assert!(refused, "a second child is refused");
        kept(
            "add second child",
            format!("{}|{}", sw_state(&sw), log.take()),
        );
        // GTK aborts here; HexTk refuses a stranger and keeps its child.
        assert_eq!(table.want("boundary|remove stranger"), "crash");
        assert!(sw.remove(&kid("s", &log)).is_err());
        assert_eq!(child_name(&sw), "viewport(a)");
        let fresh = ScrolledWindow::new().unwrap();
        let _f = OwnedWidget::new(fresh.clone());
        let got = format!("{} adj adj", sw_state(&fresh));
        sweep.check("sw new", "ctor", got.as_str(), table.want("ctor|sw new"));
        let h = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
        let with = ScrolledWindow::new_with_adjustments(Some(h.clone()), None).unwrap();
        let got = if with.hadjustment().same_owner(&h) {
            "set"
        } else {
            "other"
        };
        sweep.check(
            "sw new with hadjustment",
            "ctor",
            got,
            table.want("ctor|sw new with hadjustment"),
        );
        let vp = Viewport::new(None, None);
        sweep.check(
            "vp new",
            "ctor",
            vp_state(&vp).as_str(),
            table.want("ctor|vp new"),
        );
        let vp = Viewport::new(Some(h.clone()), None);
        let got = if vp.hadjustment().same_owner(&h) {
            "set"
        } else {
            "other"
        };
        sweep.check(
            "vp new with hadjustment",
            "ctor",
            got,
            table.want("ctor|vp new with hadjustment"),
        );
        sweep.finish();
    });
}

/// Question: GTK's set_min_content_height stores -5 silently (only -1 is documented as unset);
/// HexTk refuses every negative limit but -1 with InvalidSizing.
#[test]
#[ignore = "question: GTK stores a negative content minimum other than -1 without a warning"]
fn scrolled_window_stores_a_negative_content_minimum_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let log = Log::default();
        let sw = ScrolledWindow::new().unwrap();
        let _owned = OwnedWidget::new(sw.clone());
        watch(&sw.widget(), &SW_PROPS, &log);
        let _ = sw.set_max_content_width(100);
        let _ = sw.set_max_content_width(10);
        log.take();
        let _ = sw.set_min_content_height(-5);
        let got = format!("{}|{}", sw_state(&sw), log.take());
        assert_eq!(got, table.want("boundary|min height -5"));
    });
}
