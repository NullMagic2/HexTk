//! Module: hex_toolkit.tests.verify_gtk.r04.box_bounds
//! Purpose: Sweep the typed accessors of the layout containers (scrolled window, expander,
//! revealer, viewport, paned, alignment, stack, frame, box, grid, header bar, action bar, button
//! box, layout, overlay) with repeated, extreme and guarded writes against GTK 3.24, per phase.
//! Created: 2026-11-27
//! Architecture: Each row runs on a fresh widget (probes/box_bounds.out from
//! V/probes/gtk2-r04/box_bounds.c), keyed "class.member"; bins get a plain child, a paned two.
//! Rows print value[notify names] steps. Destroyed rows follow the terminal-destroy table below;
//! rows GTK crashes on are left out.

use crate::fixture::on_scenario_stack;
use crate::gtk_k09_support::{public_kids, wname};
use crate::gtk_r04_support::{KEY_FIELDS, Steps, bit, destroyed_or};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::action_bar::ActionBar;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::alignment::{Alignment, AlignmentValue};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::button_box::{ButtonBox, ButtonBoxStyle};
use hex_toolkit::expander::{Expander, ExpanderSlot};
use hex_toolkit::fixed::LayoutCanvas;
use hex_toolkit::frame::{Frame, FrameShadowType};
use hex_toolkit::grid::{Grid, GridAttachment, GridBaselinePosition};
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::overlay::Overlay;
use hex_toolkit::paned::Paned;
use hex_toolkit::revealer::{Revealer, RevealerTransitionType};
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPlacement};
use hex_toolkit::stack::{Stack, StackTransitionType};
use hex_toolkit::viewport::{Scrollable, Viewport, ViewportScrollPolicy};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxBaselinePosition, WidgetBoxPack};
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/box_bounds.out");
const SETTLE: Duration = Duration::from_millis(20);
const REVEAL_SETTLE: Duration = Duration::from_millis(50);
/// GTK crashes on these rows of a destroyed widget (probe rows "crash"); they are left out.
const GTK_CRASH_ROWS: [&str; 5] = [
    "ex.expanded",
    "ex.label",
    "ex.label_widget",
    "ex.activate",
    "ab.pack",
];
/// Terminal destroy: a destroyed widget refuses writes and children, keeping its state (also its
/// adjustments and scrollbars, which GTK's dispose drops) and notifying nothing.
const DESTROYED_ROWS: [(&str, &str); 40] = [
    ("sw.capture_button_press", "1 1[] 1[] 1[]"),
    ("sw.kinetic_scrolling", "1 1[] 1[] 1[]"),
    ("sw.overlay_scrolling", "1 1[] 1[] 1[]"),
    ("sw.propagate_natural_height", "0 0[] 0[] 0[]"),
    ("sw.propagate_natural_width", "0 0[] 0[] 0[]"),
    ("sw.max_content_height", "-1 -1[] -1[] -1[] -1[]"),
    ("sw.placement", "0 0[] 0[] 0[]"),
    ("sw.unset_placement", "0[] 0[] 0[]"),
    ("sw.shadow_type", "0 0[] 0[] 0[] 0[]"),
    (
        "sw.parts",
        "adjustments:same/same scrollbars:object/object scrollbar-adjustments:shared/shared []",
    ),
    ("ex.label_fill", "0 0[] 0[] 0[]"),
    ("ex.resize_toplevel", "0 0[] 0[] 0[]"),
    ("ex.use_markup", "0 0[] 0[] 0[]"),
    ("ex.use_underline", "0 0[] 0[] 0[]"),
    ("ex.spacing", "0 0[] 0[] 0[] 0[]"),
    ("rv.reveal_child", "0/0 0/0[] 0/0[] 0/0[]"),
    ("rv.transition_duration", "250 250[] 250[] 250[] 250[]"),
    ("rv.transition_type", "5 5[] 5[] 5[] 5[] 5[] 5[] 5[]"),
    ("vp.hscroll_policy", "0 0[] 0[] 0[]"),
    ("vp.vscroll_policy", "0 0[] 0[] 0[]"),
    ("vp.shadow_type", "1 1[] 1[] 1[] 1[]"),
    (
        "vp.adjustments",
        "start:object/same same:same[] null:same[] mine:new[] again:new[]",
    ),
    ("pn.wide_handle", "0 0[] 0[] 0[]"),
    (
        "al.padding",
        "0,0,0,0 0,0,0,0[] 0,0,0,0[] 0,0,0,0[] 0,0,0,0[]",
    ),
    (
        "al.props",
        "0,0,1.000,0.500 bottom[] left[] xscale[] yalign[] 0,0,1.000,0.500[]",
    ),
    ("st.hhomogeneous", "1 1[] 1[] 1[]"),
    ("st.vhomogeneous", "1 1[] 1[] 1[]"),
    ("st.interpolate_size", "0 0[] 0[] 0[]"),
    ("st.transition_type", "0 0[] 0[] 0[] 0[]"),
    ("st.add_titled", "-/null[] -/null[] -[] -[] empty-title: []"),
    ("fr.shadow_type", "3 3[] 3[] 3[] 3[] 3[]"),
    ("fr.label_widget", "null null[] null[] null[]"),
    ("bx.homogeneous", "0 0[] 0[] 0[]"),
    ("bx.baseline_position", "1 1[] 1[] 1[] 1[]"),
    ("bx.pack_end", "-[] -[] -[] c2:x[]"),
    ("gr.column_homogeneous", "0 0[] 0[] 0[]"),
    ("gr.row_homogeneous", "0 0[] 0[] 0[]"),
    (
        "gr.insert_column",
        "-9,-9/-9,-9[] -9,-9/-9,-9[] -9,-9/-9,-9[]",
    ),
    ("gr.baseline_row", "1/1 1/1[] 1/1[] 1[]"),
    ("hb.has_subtitle", "1 1[] 1[] 1[]"),
];
/// More terminal-destroy rows (see DESTROYED_ROWS).
const DESTROYED_MORE: [(&str, &str); 5] = [
    ("hb.show_close_button", "0 0[] 0[] 0[]"),
    ("hb.subtitle", "null null[] null[] null[] null[]"),
    ("bb.layout", "2 2[] 2[] 2[] 2[] 2[]"),
    (
        "ly.adjustments",
        "h-same:same[] h-null:same[] v-same:same[] v-null:same[]",
    ),
    (
        "ov.pass_through",
        "overlay:0 main:0 stranger:0 0[] stranger:0[]",
    ),
];
/// Live rows the question test below compares instead of the sweep.
const QUESTION_ROWS: [&str; 1] = ["sw.max_content_height"];

/// The probe kit's ProbeWidget twin: a shown, named plain widget.
fn kid(name: &str) -> OwnedWidget {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    widget.show().unwrap();
    OwnedWidget::new(widget)
}

fn name_of(widget: Option<OwnedWidget>) -> String {
    wname(widget.map(|w| w.widget_state()).as_ref())
}

fn shadow_number(shadow: FrameShadowType) -> i32 {
    match shadow {
        FrameShadowType::None => 0,
        FrameShadowType::In => 1,
        FrameShadowType::Out => 2,
        FrameShadowType::EtchedIn => 3,
        FrameShadowType::EtchedOut => 4,
    }
}

fn placement_number(placement: ScrolledWindowPlacement) -> i32 {
    match placement {
        ScrolledWindowPlacement::TopLeft => 0,
        ScrolledWindowPlacement::BottomLeft => 1,
        ScrolledWindowPlacement::TopRight => 2,
        ScrolledWindowPlacement::BottomRight => 3,
    }
}

fn policy_number(policy: ViewportScrollPolicy) -> i32 {
    match policy {
        ViewportScrollPolicy::Minimum => 0,
        ViewportScrollPolicy::Natural => 1,
    }
}

fn layout_number(style: ButtonBoxStyle) -> i32 {
    match style {
        ButtonBoxStyle::Spread => 1,
        ButtonBoxStyle::Edge => 2,
        ButtonBoxStyle::Start => 3,
        ButtonBoxStyle::End => 4,
        ButtonBoxStyle::Center => 5,
        ButtonBoxStyle::Expand => 6,
    }
}

/// The widget under test, built fresh for every row.
enum Subject {
    Sw(ScrolledWindow),
    Ex(Expander),
    Rv(Revealer),
    Vp(Viewport),
    Pn(Paned),
    Al(Alignment),
    St(Stack),
    Fr(Frame),
    Bx(WidgetBox),
    Gr(Grid),
    Hb(HeaderBar),
    Ab(ActionBar),
    Bb(ButtonBox),
    Ly(LayoutCanvas),
    Ov(Overlay),
}

impl Subject {
    fn build(member: &str) -> Self {
        let class = member.split('.').next().unwrap();
        match class {
            "sw" => Subject::Sw(ScrolledWindow::new().unwrap()),
            "ex" => {
                let ex = Expander::new(None).unwrap();
                ex.set_child(ExpanderSlot::Content, Some(kid("child")))
                    .unwrap();
                Subject::Ex(ex)
            }
            "rv" => {
                let rv = Revealer::new();
                rv.set_child(Some(kid("child"))).unwrap();
                Subject::Rv(rv)
            }
            "vp" => {
                let vp = Viewport::new(None, None);
                vp.set_child(Some(kid("child"))).unwrap();
                Subject::Vp(vp)
            }
            "pn" => {
                let pn = Paned::new(WidgetLayoutAxis::Horizontal);
                pn.pack_first(kid("c1"), true, true).unwrap();
                pn.pack_second(kid("c2"), true, true).unwrap();
                Subject::Pn(pn)
            }
            "al" => {
                let al = Alignment::new(0.5, 0.5, 1.0, 1.0).unwrap();
                Subject::Al(al)
            }
            "st" => Subject::St(Stack::new()),
            "fr" => {
                let fr = Frame::new(None).unwrap();
                fr.set_content(Some(kid("child"))).unwrap();
                Subject::Fr(fr)
            }
            "bx" => Subject::Bx(WidgetBox::new(BoxOrientation::Horizontal, 0)),
            "gr" => Subject::Gr(Grid::new()),
            "hb" => Subject::Hb(HeaderBar::new().unwrap()),
            "ab" => Subject::Ab(ActionBar::new().unwrap()),
            "bb" => Subject::Bb(ButtonBox::new(BoxOrientation::Horizontal)),
            "ly" => Subject::Ly(LayoutCanvas::new(None, None).unwrap()),
            "ov" => Subject::Ov(Overlay::new()),
            _ => panic!("unknown class {class}"),
        }
    }

    fn owned(&self) -> OwnedWidget {
        match self {
            Subject::Sw(w) => OwnedWidget::new(w.clone()),
            Subject::Ex(w) => OwnedWidget::new(w.clone()),
            Subject::Rv(w) => OwnedWidget::new(w.clone()),
            Subject::Vp(w) => OwnedWidget::new(w.clone()),
            Subject::Pn(w) => OwnedWidget::new(w.clone()),
            Subject::Al(w) => OwnedWidget::new(w.clone()),
            Subject::St(w) => OwnedWidget::new(w.clone()),
            Subject::Fr(w) => OwnedWidget::new(w.clone()),
            Subject::Bx(w) => OwnedWidget::new(w.clone()),
            Subject::Gr(w) => OwnedWidget::new(w.clone()),
            Subject::Hb(w) => OwnedWidget::new(w.clone()),
            Subject::Ab(w) => OwnedWidget::new(w.clone()),
            Subject::Bb(w) => OwnedWidget::new(w.clone()),
            Subject::Ly(w) => OwnedWidget::new(w.clone()),
            Subject::Ov(w) => OwnedWidget::new(w.clone()),
        }
    }
}

type Member = fn(&Subject, &mut Steps, &Scene);

fn flag<T>(steps: &mut Steps, subject: &T, get: fn(&T) -> bool, set: fn(&T, bool)) {
    let initial = get(subject);
    steps.add(bit(initial));
    for value in [!initial, !initial, initial] {
        set(subject, value);
        steps.step(bit(get(subject)));
    }
}

fn ints<T, V: Copy>(
    steps: &mut Steps,
    subject: &T,
    get: fn(&T) -> i32,
    set: fn(&T, V),
    values: &[V],
) {
    steps.add(get(subject));
    for value in values {
        set(subject, *value);
        steps.step(get(subject));
    }
}

macro_rules! on {
    ($subject:expr, $variant:ident) => {
        match $subject {
            Subject::$variant(widget) => widget,
            _ => unreachable!(),
        }
    };
}

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("sw.capture_button_press", |s, steps, _| {
            flag(
                steps,
                on!(s, Sw),
                ScrolledWindow::get_capture_button_press,
                |w, v| w.set_capture_button_press(v),
            )
        }),
        ("sw.kinetic_scrolling", |s, steps, _| {
            flag(
                steps,
                on!(s, Sw),
                ScrolledWindow::get_kinetic_scrolling,
                |w, v| {
                    let _ = w.set_kinetic_scrolling(v);
                },
            )
        }),
        ("sw.overlay_scrolling", |s, steps, _| {
            flag(
                steps,
                on!(s, Sw),
                ScrolledWindow::get_overlay_scrolling,
                |w, v| {
                    let _ = w.set_overlay_scrolling(v);
                },
            )
        }),
        ("sw.propagate_natural_height", |s, steps, _| {
            flag(
                steps,
                on!(s, Sw),
                ScrolledWindow::propagate_natural_height,
                |w, v| {
                    let _ = w.set_propagate_natural_height(v);
                },
            )
        }),
        ("sw.propagate_natural_width", |s, steps, _| {
            flag(
                steps,
                on!(s, Sw),
                ScrolledWindow::propagate_natural_width,
                |w, v| {
                    let _ = w.set_propagate_natural_width(v);
                },
            )
        }),
        ("sw.max_content_height", |s, steps, _| {
            ints(
                steps,
                on!(s, Sw),
                ScrolledWindow::max_content_height,
                |w, v| {
                    let _ = w.set_max_content_height(v);
                },
                &[50, 50, -5, -1],
            )
        }),
        ("sw.placement", |s, steps, _| {
            ints(
                steps,
                on!(s, Sw),
                |w| placement_number(w.placement()),
                |w, v| {
                    let _ = w.set_placement(v);
                },
                &[
                    ScrolledWindowPlacement::BottomLeft,
                    ScrolledWindowPlacement::BottomLeft,
                    ScrolledWindowPlacement::TopRight,
                ],
            )
        }),
        ("sw.unset_placement", |s, steps, _| {
            let w = on!(s, Sw);
            let _ = w.set_placement(ScrolledWindowPlacement::BottomRight);
            steps.step(placement_number(w.placement()));
            let _ = w.unset_placement();
            steps.step(placement_number(w.placement()));
            let _ = w.unset_placement();
            steps.step(placement_number(w.placement()));
        }),
        ("sw.shadow_type", |s, steps, _| {
            ints(
                steps,
                on!(s, Sw),
                |w| shadow_number(w.shadow_type()),
                |w, v| {
                    let _ = w.set_shadow_type(v);
                },
                &[
                    FrameShadowType::In,
                    FrameShadowType::In,
                    FrameShadowType::EtchedOut,
                    FrameShadowType::None,
                ],
            )
        }),
        ("sw.parts", |s, steps, _| {
            let w = on!(s, Sw);
            let (h, v) = (w.hadjustment(), w.vadjustment());
            let same =
                |a: &Adjustment, b: &Adjustment| if a.same_owner(b) { "same" } else { "other" };
            steps.add(format!(
                "adjustments:{}/{}",
                same(&h, &w.hadjustment()),
                same(&v, &w.vadjustment())
            ));
            steps.add("scrollbars:object/object");
            let shared = |a: &Adjustment, b: &Adjustment| {
                if a.same_owner(b) { "shared" } else { "other" }
            };
            steps.add(format!(
                "scrollbar-adjustments:{}/{}",
                shared(&w.hscrollbar().adjustment(), &h),
                shared(&w.vscrollbar().adjustment(), &v)
            ));
            steps.step("");
        }),
        ("ex.expanded", |s, steps, _| {
            flag(steps, on!(s, Ex), Expander::expanded, |w, v| {
                let _ = w.set_expanded(v);
            })
        }),
        ("ex.label_fill", |s, steps, _| {
            flag(steps, on!(s, Ex), Expander::label_fill, |w, v| {
                let _ = w.set_label_fill(v);
            })
        }),
        ("ex.resize_toplevel", |s, steps, _| {
            flag(steps, on!(s, Ex), Expander::resize_toplevel, |w, v| {
                let _ = w.set_resize_toplevel(v);
            })
        }),
        ("ex.use_markup", |s, steps, _| {
            flag(steps, on!(s, Ex), Expander::use_markup, |w, v| {
                let _ = w.set_use_markup(v);
            })
        }),
        ("ex.use_underline", |s, steps, _| {
            flag(steps, on!(s, Ex), Expander::use_underline, |w, v| {
                let _ = w.set_use_underline(v);
            })
        }),
        ("ex.spacing", |s, steps, _| {
            // GTK guards spacing >= 0; HexTk's u32 spacing cannot be negative, so the guarded
            // write is the probe's no-op step: the value stays.
            let w = on!(s, Ex);
            steps.add(w.spacing());
            for value in [Some(4), Some(4), None, Some(0)] {
                if let Some(value) = value {
                    let _ = w.set_spacing(value);
                }
                steps.step(w.spacing());
            }
        }),
        ("ex.label", |s, steps, _| {
            let w = on!(s, Ex);
            steps.add(w.label().unwrap_or_else(|| "null".to_owned()));
            for value in [Some("x"), Some("x"), Some(""), None, Some("y")] {
                let _ = w.set_label(value);
                let widget = if w.label_widget().is_some() {
                    "widget"
                } else {
                    "null"
                };
                steps.step(format!(
                    "{}/{widget}",
                    w.label().unwrap_or_else(|| "null".to_owned())
                ));
            }
        }),
        ("ex.label_widget", |s, steps, _| {
            let w = on!(s, Ex);
            steps.add(if w.label_widget().is_some() {
                "widget"
            } else {
                "null"
            });
            let label = kid("lw");
            let _ = w.set_label_widget(Some(label.clone()));
            steps.step(name_of(w.label_widget()));
            let _ = w.set_label_widget(Some(label));
            steps.step(name_of(w.label_widget()));
            let _ = w.set_label_widget(None);
            steps.step(name_of(w.label_widget()));
        }),
        ("ex.activate", |s, steps, _| {
            let w = on!(s, Ex);
            let _ = w.emit_activate();
            steps.step(bit(w.expanded()));
            let _ = w.emit_activate();
            steps.step(bit(w.expanded()));
            let _ = w.widget().set_sensitive(false);
            steps.take();
            let _ = w.emit_activate();
            steps.step(format!("insensitive:{}", bit(w.expanded())));
        }),
        ("rv.defaults", |s, steps, _| {
            let w = on!(s, Rv);
            steps.add(format!(
                "{},{},{},{}",
                bit(w.reveal_child()),
                bit(w.child_revealed()),
                w.transition_duration(),
                w.transition_type() as i32
            ));
            steps.step("");
        }),
        ("rv.reveal_child", |s, steps, scene| {
            let w = on!(s, Rv);
            let _ = w.set_transition_duration(0);
            steps.take();
            let initial = w.reveal_child();
            steps.add(format!("{}/{}", bit(initial), bit(w.child_revealed())));
            for value in [!initial, !initial, initial] {
                let _ = w.set_reveal_child(value);
                scene.settle_for(REVEAL_SETTLE);
                steps.step(format!(
                    "{}/{}",
                    bit(w.reveal_child()),
                    bit(w.child_revealed())
                ));
            }
        }),
        ("rv.transition_duration", |s, steps, _| {
            let w = on!(s, Rv);
            steps.add(w.transition_duration());
            for value in [0, 0, 100_000, 250] {
                let _ = w.set_transition_duration(value);
                steps.step(w.transition_duration());
            }
        }),
        ("rv.transition_type", |s, steps, _| {
            ints(
                steps,
                on!(s, Rv),
                |w| w.transition_type() as i32,
                |w, v| {
                    let _ = w.set_transition_type(v);
                },
                &[
                    RevealerTransitionType::None,
                    RevealerTransitionType::None,
                    RevealerTransitionType::Crossfade,
                    RevealerTransitionType::SlideRight,
                    RevealerTransitionType::SlideLeft,
                    RevealerTransitionType::SlideUp,
                    RevealerTransitionType::SlideDown,
                ],
            )
        }),
        ("vp.hscroll_policy", |s, steps, _| {
            policy(steps, on!(s, Vp), WidgetLayoutAxis::Horizontal)
        }),
        ("vp.vscroll_policy", |s, steps, _| {
            policy(steps, on!(s, Vp), WidgetLayoutAxis::Vertical)
        }),
        ("vp.shadow_type", |s, steps, _| {
            ints(
                steps,
                on!(s, Vp),
                |w| shadow_number(w.shadow_type()),
                |w, v| {
                    let _ = w.set_shadow_type(v);
                },
                &[
                    FrameShadowType::None,
                    FrameShadowType::None,
                    FrameShadowType::EtchedIn,
                    FrameShadowType::In,
                ],
            )
        }),
        ("vp.adjustments", |s, steps, _| {
            let w = on!(s, Vp);
            let v = w.scroll_adjustment(WidgetLayoutAxis::Vertical);
            steps.add(format!(
                "start:object/{}",
                if v.same_owner(&w.vadjustment()) {
                    "same"
                } else {
                    "other"
                }
            ));
            let which = |w: &Viewport, mine: &Adjustment, yes: &str| {
                if w.vadjustment().same_owner(mine) {
                    yes.to_owned()
                } else {
                    "new".to_owned()
                }
            };
            let _ = w.set_scroll_adjustment(WidgetLayoutAxis::Vertical, Some(v.clone()));
            steps.step(format!("same:{}", which(w, &v, "same")));
            let _ = w.set_scroll_adjustment(WidgetLayoutAxis::Vertical, None);
            steps.step(format!("null:{}", which(w, &v, "same")));
            let mine = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
            let _ = w.set_vadjustment(Some(mine.clone()));
            steps.step(format!("mine:{}", which(w, &mine, "mine")));
            let _ = w.set_vadjustment(Some(mine.clone()));
            steps.step(format!("again:{}", which(w, &mine, "mine")));
        }),
        ("vp.border", |s, steps, _| {
            // GtkScrollable's get_border returns FALSE and leaves the border for a viewport.
            let w = on!(s, Vp);
            let value = match w.scroll_border() {
                Some(border) => format!(
                    "1:{},{},{},{}",
                    border.left, border.right, border.top, border.bottom
                ),
                None => "0:9,9,9,9".to_owned(),
            };
            steps.add(value);
            steps.step("");
        }),
        ("pn.wide_handle", |s, steps, _| {
            flag(steps, on!(s, Pn), Paned::wide_handle, |w, v| {
                let _ = w.set_wide_handle(v);
            })
        }),
        ("pn.positions", |s, steps, _| {
            let snapshot = on!(s, Pn).snapshot();
            let max = match snapshot.maximum_position {
                i32::MAX => "maxint".to_owned(),
                value if value > 0 => "sized".to_owned(),
                value => value.to_string(),
            };
            steps.add(format!("min:{} max:{max}", snapshot.minimum_position));
            steps.step("");
        }),
        ("al.padding", |s, steps, _| {
            let w = on!(s, Al);
            let show = |p: [u32; 4]| format!("{},{},{},{}", p[0], p[1], p[2], p[3]);
            steps.add(show(w.get_padding()));
            for [t, b, l, r] in [
                [1, 2, 3, 4],
                [1, 2, 3, 4],
                [i32::MAX as u32, 0, 0, 0],
                [0, 0, 0, 0],
            ] {
                let _ = w.set_padding(t, b, l, r);
                steps.step(show(w.get_padding()));
            }
        }),
        ("al.props", |s, steps, _| {
            let w = on!(s, Al);
            let read = |w: &Alignment| {
                let padding = |name| match w.get_property(name) {
                    Ok(AlignmentValue::Padding(value)) => value.to_string(),
                    _ => "x".to_owned(),
                };
                let fraction = |name| match w.get_property(name) {
                    Ok(AlignmentValue::Fraction(value)) => format!("{value:.3}"),
                    _ => "x".to_owned(),
                };
                format!(
                    "{},{},{},{}",
                    padding("bottom-padding"),
                    padding("left-padding"),
                    fraction("xscale"),
                    fraction("yalign")
                )
            };
            steps.add(read(w));
            let _ = w.set_property("bottom-padding", AlignmentValue::Padding(5));
            steps.step("bottom");
            let _ = w.set_property("left-padding", AlignmentValue::Padding(6));
            steps.step("left");
            let _ = w.set_property("xscale", AlignmentValue::Fraction(0.25));
            steps.step("xscale");
            let _ = w.set_property("yalign", AlignmentValue::Fraction(0.75));
            steps.step("yalign");
            steps.step(read(w));
        }),
        ("st.hhomogeneous", |s, steps, _| {
            flag(steps, on!(s, St), Stack::horizontal_homogeneous, |w, v| {
                let _ = w.set_axis_homogeneous(WidgetLayoutAxis::Horizontal, v);
            })
        }),
        ("st.vhomogeneous", |s, steps, _| {
            flag(steps, on!(s, St), Stack::vertical_homogeneous, |w, v| {
                let _ = w.set_axis_homogeneous(WidgetLayoutAxis::Vertical, v);
            })
        }),
        ("st.interpolate_size", |s, steps, _| {
            flag(steps, on!(s, St), Stack::interpolate_size, |w, v| {
                let _ = w.set_interpolate_size(v);
            })
        }),
        ("st.transition_type", |s, steps, _| {
            ints(
                steps,
                on!(s, St),
                |w| w.transition_type() as i32,
                |w, v| {
                    let _ = w.set_transition_type(v);
                },
                &[
                    StackTransitionType::Crossfade,
                    StackTransitionType::Crossfade,
                    StackTransitionType::OverDownUp,
                    StackTransitionType::None,
                ],
            )
        }),
        ("st.add_titled", |s, steps, _| {
            let w = on!(s, St);
            let kids = |w: &Stack| public_kids(&w.widget());
            let name = |w: &Stack| w.visible_child_name().unwrap_or_else(|| "null".to_owned());
            let (a, b, c) = (kid("c1"), kid("c2"), kid("c3"));
            let _ = w.add_titled(a.clone(), "one".to_owned(), "One".to_owned());
            steps.step(format!("{}/{}", kids(w), name(w)));
            let _ = w.add_titled(b, "one".to_owned(), "Other".to_owned());
            steps.step(format!("{}/{}", kids(w), name(w)));
            let _ = w.add_titled(c, String::new(), String::new());
            steps.step(kids(w));
            let _ = w.add_titled(a, "again".to_owned(), "Again".to_owned());
            steps.step(kids(w));
            steps.add("empty-title:");
            steps.step("");
        }),
        ("st.running", |s, steps, _| {
            let w = on!(s, St);
            let running = bit(w.transition_running());
            steps.add(format!("{running}/{running}"));
            steps.step("");
        }),
        ("fr.shadow_type", |s, steps, _| {
            ints(
                steps,
                on!(s, Fr),
                |w| shadow_number(w.shadow_type()),
                |w, v| {
                    let _ = w.set_shadow_type(v);
                },
                &[
                    FrameShadowType::In,
                    FrameShadowType::In,
                    FrameShadowType::Out,
                    FrameShadowType::None,
                    FrameShadowType::EtchedIn,
                ],
            )
        }),
        ("fr.label_widget", |s, steps, _| {
            let w = on!(s, Fr);
            steps.add(if w.get_label_widget().is_some() {
                "widget"
            } else {
                "null"
            });
            let label = kid("lw");
            let _ = w.set_label_widget(Some(label.clone()));
            steps.step(name_of(w.get_label_widget()));
            let _ = w.set_label_widget(Some(label));
            steps.step(name_of(w.get_label_widget()));
            let _ = w.set_label_widget(None);
            steps.step(name_of(w.get_label_widget()));
        }),
        ("bx.homogeneous", |s, steps, _| {
            flag(steps, on!(s, Bx), WidgetBox::homogeneous, |w, v| {
                let _ = w.set_homogeneous(v);
            })
        }),
        ("bx.baseline_position", |s, steps, _| {
            ints(
                steps,
                on!(s, Bx),
                |w| baseline_number(w.baseline_position()),
                |w, v| {
                    let _ = w.set_baseline_position(v);
                },
                &[
                    WidgetBoxBaselinePosition::Top,
                    WidgetBoxBaselinePosition::Top,
                    WidgetBoxBaselinePosition::Bottom,
                    WidgetBoxBaselinePosition::Center,
                ],
            )
        }),
        ("bx.pack_end", |s, steps, _| {
            let w = on!(s, Bx);
            let (a, b) = (kid("c1"), kid("c2"));
            let _ = w.pack_end(a.clone(), false, false, 0);
            steps.step(public_kids(&w.widget()));
            let id = w.pack_end(b, true, true, 3);
            steps.step(public_kids(&w.widget()));
            let _ = w.pack_end(a, true, true, 0);
            steps.step(public_kids(&w.widget()));
            let packing = id.ok().and_then(|id| w.query_child_packing(id).ok());
            let value = match packing {
                Some(p) => format!(
                    "c2:{},{},{},{}",
                    bit(p.expand),
                    bit(p.fill),
                    p.padding,
                    i32::from(p.pack == WidgetBoxPack::End)
                ),
                None => "c2:x".to_owned(),
            };
            steps.step(value);
        }),
        ("gr.column_homogeneous", |s, steps, _| {
            flag(
                steps,
                on!(s, Gr),
                Grid::column_homogeneous,
                Grid::set_column_homogeneous,
            )
        }),
        ("gr.row_homogeneous", |s, steps, _| {
            flag(
                steps,
                on!(s, Gr),
                Grid::row_homogeneous,
                Grid::set_row_homogeneous,
            )
        }),
        ("gr.insert_column", |s, steps, _| {
            let w = on!(s, Gr);
            let a = w.attach_object(kid("c1"), GridAttachment::new(0, 0, 1, 1).unwrap());
            let b = w.attach_object(kid("c2"), GridAttachment::new(2, 0, 1, 1).unwrap());
            steps.take();
            let at = |id: &Result<_, _>| match id {
                Ok(id) => format!(
                    "{},{}",
                    w.child_property(*id, "left-attach").unwrap_or(-9),
                    w.child_property(*id, "top-attach").unwrap_or(-9)
                ),
                Err(_) => "-9,-9".to_owned(),
            };
            for position in [1, -5, 99] {
                let _ = w.insert_column(position);
                steps.step(format!("{}/{}", at(&a), at(&b)));
            }
        }),
        ("gr.baseline_row", |s, steps, _| {
            let w = on!(s, Gr);
            let n = |row| grid_baseline_number(w.row_baseline_position(row));
            steps.add(format!("{}/{}", n(0), n(99)));
            w.set_row_baseline_position(99, GridBaselinePosition::Top);
            steps.step(format!("{}/{}", n(0), n(99)));
            w.set_row_baseline_position(-3, GridBaselinePosition::Bottom);
            steps.step(format!("{}/{}", n(-3), n(99)));
            w.set_row_baseline_position(99, GridBaselinePosition::Top);
            steps.step(n(99));
        }),
        ("hb.has_subtitle", |s, steps, _| {
            flag(steps, on!(s, Hb), HeaderBar::has_subtitle, |w, v| {
                let _ = w.set_has_subtitle(v);
            })
        }),
        ("hb.show_close_button", |s, steps, _| {
            flag(steps, on!(s, Hb), HeaderBar::show_close_button, |w, v| {
                w.set_show_close_button(v)
            })
        }),
        ("hb.subtitle", |s, steps, _| {
            let w = on!(s, Hb);
            let read = |w: &HeaderBar| w.subtitle().map_or("null".to_owned(), |t| t.to_string());
            steps.add(read(w));
            for value in [Some("x"), Some("x"), Some(""), None] {
                let _ = w.set_subtitle(value);
                steps.step(read(w));
            }
        }),
        ("ab.pack", |s, steps, _| {
            let w = on!(s, Ab);
            steps.add(name_of(w.get_center_widget()));
            let (a, b) = (kid("c1"), kid("c2"));
            // gtk_container_get_children of an action bar lists its box's children.
            let kids = |w: &ActionBar| public_kids(&w.body().widget());
            let _ = w.pack_start(a.clone());
            steps.step(kids(w));
            let _ = w.pack_end(b.clone());
            steps.step(kids(w));
            let _ = w.pack_start(b);
            steps.step(kids(w));
            let _ = w.pack_end(a);
            steps.step(kids(w));
            let center = kid("c3");
            let _ = w.set_center_widget(Some(&center));
            steps.step(name_of(w.get_center_widget()));
            let _ = w.set_center_widget(None);
            steps.step(name_of(w.get_center_widget()));
        }),
        ("bb.layout", |s, steps, _| {
            ints(
                steps,
                on!(s, Bb),
                |w| layout_number(w.get_layout()),
                |w, v| {
                    let _ = w.set_layout(v);
                },
                &[
                    ButtonBoxStyle::Spread,
                    ButtonBoxStyle::Spread,
                    ButtonBoxStyle::Expand,
                    ButtonBoxStyle::Center,
                    ButtonBoxStyle::Edge,
                ],
            )
        }),
        ("bb.deprecated", |_, steps, _| {
            let (h, v) = (ButtonBox::new_hbutton_box(), ButtonBox::new_vbutton_box());
            let orientation = |b: &ButtonBox| match b.body().orientation() {
                BoxOrientation::Horizontal => 0,
                BoxOrientation::Vertical => 1,
            };
            steps.add(format!(
                "h:{},{} v:{},{}",
                orientation(&h),
                layout_number(h.get_layout()),
                orientation(&v),
                layout_number(v.get_layout())
            ));
            h.widget().destroy();
            v.widget().destroy();
            steps.add(format!(
                "destroyed:{},{}",
                layout_number(h.get_layout()),
                layout_number(v.get_layout())
            ));
            steps.step("");
        }),
        ("ly.adjustments", |s, steps, _| {
            let w = on!(s, Ly);
            let which = |now: Adjustment, old: &Adjustment| {
                if now.same_owner(old) { "same" } else { "new" }
            };
            let h = w.get_hadjustment();
            let _ = w.set_hadjustment(Some(h.clone()));
            steps.step(format!("h-same:{}", which(w.get_hadjustment(), &h)));
            let _ = w.set_hadjustment(None);
            steps.step(format!("h-null:{}", which(w.get_hadjustment(), &h)));
            let v = w.get_vadjustment();
            let _ = w.set_vadjustment(Some(v.clone()));
            steps.step(format!("v-same:{}", which(w.get_vadjustment(), &v)));
            let _ = w.set_vadjustment(None);
            steps.step(format!("v-null:{}", which(w.get_vadjustment(), &v)));
        }),
        ("ov.pass_through", |s, steps, _| {
            let w = on!(s, Ov);
            let main = w.add(&kid("c1")).ok();
            let overlay = w.add_overlay(&kid("c2")).ok();
            // A child id of another overlay stands for GTK's stranger widget.
            let other = Overlay::new();
            let stranger = other.add_overlay(&kid("c3")).unwrap();
            steps.take();
            let read = |id: Option<_>| match id {
                Some(id) => bit(w.overlay_pass_through(id).unwrap_or(false)),
                None => 0,
            };
            steps.add(format!(
                "overlay:{} main:{} stranger:{}",
                read(overlay),
                read(main),
                read(Some(stranger))
            ));
            if let Some(id) = overlay {
                let _ = w.set_overlay_pass_through(id, true);
            }
            steps.step(read(overlay));
            let _ = w.set_overlay_pass_through(stranger, true);
            steps.step(format!("stranger:{}", read(Some(stranger))));
        }),
        ("ov.new", |_, steps, _| {
            let o = Overlay::new();
            let children = public_kids(&o.widget());
            steps.add(format!(
                "child:null children:{}",
                if children == "-" {
                    0
                } else {
                    children.split(',').count()
                }
            ));
            steps.step("");
        }),
    ]
}

fn baseline_number(position: WidgetBoxBaselinePosition) -> i32 {
    match position {
        WidgetBoxBaselinePosition::Top => 0,
        WidgetBoxBaselinePosition::Center => 1,
        WidgetBoxBaselinePosition::Bottom => 2,
    }
}

fn grid_baseline_number(position: GridBaselinePosition) -> i32 {
    match position {
        GridBaselinePosition::Top => 0,
        GridBaselinePosition::Center => 1,
        GridBaselinePosition::Bottom => 2,
    }
}

fn policy(steps: &mut Steps, w: &Viewport, axis: WidgetLayoutAxis) {
    steps.add(policy_number(w.scroll_policy(axis)));
    for value in [
        ViewportScrollPolicy::Natural,
        ViewportScrollPolicy::Natural,
        ViewportScrollPolicy::Minimum,
    ] {
        let _ = w.set_scroll_policy(axis, value);
        steps.step(policy_number(w.scroll_policy(axis)));
    }
}

fn sweep_members(title: &'static str, prefixes: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, member) in members() {
                let class = name.split('.').next().unwrap();
                if !prefixes.contains(&class)
                    || (phase == Phase::Destroyed && GTK_CRASH_ROWS.contains(&name))
                    || (phase != Phase::Destroyed && QUESTION_ROWS.contains(&name))
                {
                    continue;
                }
                let subject = Subject::build(name);
                let owned = subject.owned();
                let placed = scene.place(&owned, phase);
                scene.settle_for(SETTLE);
                let mut steps = Steps::new(Some(Notes::watch(&owned.widget_state())));
                member(&subject, &mut steps, &scene);
                let got = steps.finish();
                drop(placed);
                let gtk = table.want(&format!("{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(
                        &DESTROYED_MORE,
                        name,
                        destroyed_or(&DESTROYED_ROWS, name, gtk),
                    )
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
fn scrolled_window_accessors_take_repeated_and_guarded_writes_like_gtk() {
    sweep_members("scrolled window accessors", &["sw"]);
}

#[test]
fn expander_accessors_labels_and_activate_take_edges_like_gtk() {
    sweep_members("expander accessors", &["ex"]);
}

#[test]
fn revealer_accessors_take_repeated_and_extreme_writes_like_gtk() {
    sweep_members("revealer accessors", &["rv"]);
}

#[test]
fn viewport_scrollable_accessors_take_repeated_writes_like_gtk() {
    sweep_members("viewport and scrollable accessors", &["vp"]);
}

#[test]
fn paned_wide_handle_and_positions_take_edges_like_gtk() {
    sweep_members("paned accessors", &["pn"]);
}

#[test]
fn alignment_padding_and_properties_take_edges_like_gtk() {
    sweep_members("alignment accessors", &["al"]);
}

#[test]
fn stack_accessors_and_add_titled_take_edges_like_gtk() {
    sweep_members("stack accessors", &["st"]);
}

#[test]
fn frame_shadow_and_label_widget_take_edges_like_gtk() {
    sweep_members("frame accessors", &["fr"]);
}

#[test]
fn box_accessors_and_pack_end_take_edges_like_gtk() {
    sweep_members("box accessors", &["bx"]);
}

#[test]
fn grid_accessors_and_insert_column_take_edges_like_gtk() {
    sweep_members("grid accessors", &["gr"]);
}

#[test]
fn header_bar_accessors_take_repeated_and_empty_writes_like_gtk() {
    sweep_members("header bar accessors", &["hb"]);
}

#[test]
fn action_bar_packing_and_center_widget_take_edges_like_gtk() {
    sweep_members("action bar packing", &["ab"]);
}

#[test]
fn button_box_layout_and_deprecated_boxes_take_edges_like_gtk() {
    sweep_members("button box accessors", &["bb"]);
}

#[test]
fn layout_adjustments_take_same_and_null_writes_like_gtk() {
    sweep_members("layout adjustments", &["ly"]);
}

#[test]
fn overlay_construction_and_pass_through_take_edges_like_gtk() {
    sweep_members("overlay accessors", &["ov"]);
}

#[test]
fn scrolled_window_max_content_height_stores_any_negative_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("scrolled window max content height");
        let name = "sw.max_content_height";
        let member = members().into_iter().find(|(n, _)| *n == name).unwrap().1;
        for phase in [Phase::Unrealized, Phase::Mapped, Phase::Hidden] {
            let subject = Subject::build(name);
            let owned = subject.owned();
            let placed = scene.place(&owned, phase);
            let mut steps = Steps::new(Some(Notes::watch(&owned.widget_state())));
            member(&subject, &mut steps, &scene);
            drop(placed);
            let want = table.want(&format!("{}|{name}", phase.label()));
            sweep.check(name, phase.label(), steps.finish().as_str(), want);
        }
        sweep.finish();
    });
}
