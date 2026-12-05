//! Module: hex_toolkit.tests.verify_deep.gaps.popovers
//! Purpose: Verify GtkWindow popover management and gtk-menu-bar-accel on Xvfb: window child
//! with its own GdkWindow, placement (side, flip, clamp, pointing-to), stacking, real clicks,
//! Escape and outside dismissal with focus return, following the anchor; PopoverMenu,
//! ModelButton and MenuButton clicks; F10 with and without a menu bar, rebound setting.
//! Created: 2026-11-17
//! Architecture: Scenes reuse the d01 Scene (gtk_init on Xvfb, XTEST, bounded settling) and
//! the d05 MenuScene. A Fixed of known size holds the anchor so placements follow GTK's
//! formulas. Function keys go out by keycode: xdotool adds Alt to them on the Xvfb keymap.

use crate::deep_d01_harness::{PRIMARY_BUTTON, QUIET_PERIOD, SETTLE_DEADLINE, Scene, xdotool};
use crate::deep_d05_harness::{MenuScene, append_item, take};
use crate::fixture::{NameLog, on_scenario_stack, same_widget};
use hex_toolkit::action::{Action, ActionEnvironment};
use hex_toolkit::application::{ApplicationMenu, ApplicationMenuItem};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::fixed::{Fixed, FixedChildId};
use hex_toolkit::gdk_window::{GdkWindow, GdkWindowParent};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::menu::MenuBar;
use hex_toolkit::menu_button::MenuButton;
use hex_toolkit::model_button::{ModelButton, ModelButtonValue};
use hex_toolkit::popover::{Popover, PopoverMenu, PopoverPosition};
use hex_toolkit::settings::SettingValue;
use hex_toolkit::widget::{Button, WidgetEventKind, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;

/// The Fixed area the anchors live in; large enough for every side to fit somewhere.
const AREA_WIDTH: i32 = 420;
const AREA_HEIGHT: i32 = 320;
const ANCHOR_WIDTH: i32 = 60;
const ANCHOR_HEIGHT: i32 = 30;
/// The popover content's size request.
const CONTENT_WIDTH: i32 = 100;
const CONTENT_HEIGHT: i32 = 50;
/// An anchor position with room on every side.
const CENTER: (i32, i32) = (180, 140);
/// Margin of an anchor placed against an edge of the area.
const EDGE: i32 = 4;
/// A rectangle inside the anchor for pointing-to.
const POINTED: GdkRectangle = GdkRectangle {
    x: 40,
    y: 5,
    width: 10,
    height: 10,
};
/// gtkpopover.c TAIL_HEIGHT: the tail's depth on the axis of the popover's side.
const TAIL_DEPTH: i32 = 12;
const MENU_BAR_ACCEL: &str = "gtk-menu-bar-accel";
/// A rebound gtk-menu-bar-accel and the xdotool chord that types it.
const REBOUND_ACCEL: &str = "<Control>m";
const REBOUND_CHORD: &str = "ctrl+m";

/// Presses and releases the key whose base keysym is the given name, by its keycode, so no
/// modifier is added (xdotool picks a level with Alt for Xvfb's function keys).
pub fn press_plain_key(keysym: &str) {
    let output = std::process::Command::new("xmodmap")
        .arg("-pke")
        .output()
        .expect("run xmodmap");
    let table = String::from_utf8_lossy(&output.stdout);
    let keycode = table
        .lines()
        .find_map(|line| {
            let (code, symbols) = line.strip_prefix("keycode")?.split_once('=')?;
            (symbols.split_whitespace().next() == Some(keysym)).then(|| code.trim().to_owned())
        })
        .expect("the keysym has a keycode");
    xdotool(&["key", &keycode]);
}

/// A shown toplevel whose content is a Fixed of AREA size holding the anchor at a point.
struct FixedScene {
    scene: Scene,
    fixed: Fixed,
    anchor: Button,
    anchor_id: FixedChildId,
}

impl FixedScene {
    fn open(at: (i32, i32)) -> Self {
        let fixed = Fixed::new();
        fixed
            .widget()
            .set_size_request(AREA_WIDTH, AREA_HEIGHT)
            .unwrap();
        let anchor = Button::new("anchor");
        anchor
            .widget()
            .set_size_request(ANCHOR_WIDTH, ANCHOR_HEIGHT)
            .unwrap();
        anchor.widget().show().unwrap();
        let anchor_id = fixed
            .put(&OwnedWidget::new(anchor.clone()), at.0, at.1)
            .unwrap();
        let scene = Scene::open(&OwnedWidget::new(fixed.clone()));
        scene.focus_native();
        Self {
            scene,
            fixed,
            anchor,
            anchor_id,
        }
    }

    /// A popover on the anchor holding one sized focusable button, transitions off.
    fn popover(&self, position: PopoverPosition) -> (Popover, Button) {
        let popover = Popover::new(Some(&self.anchor.widget())).unwrap();
        popover.set_transitions_enabled(false).unwrap();
        popover.set_position(position).unwrap();
        let inside = sized_button("inside");
        popover
            .set_child(Some(&OwnedWidget::new(inside.clone())))
            .unwrap();
        (popover, inside)
    }

    fn popup(&self, popover: &Popover) {
        popover.popup().unwrap();
        assert!(
            self.scene.settle_until(|| popover.widget().get_mapped()
                && own_window(popover).is_logically_viewable().unwrap_or(false)),
            "popover maps: {:?}",
            popover.take_error()
        );
    }

    /// The anchor's rectangle in toplevel coordinates.
    fn anchor_rect(&self) -> GdkRectangle {
        let (x, y) = self.scene.point_in(&self.anchor.widget(), 0, 0);
        let allocation = self.anchor.widget().allocation();
        GdkRectangle {
            x,
            y,
            width: allocation.width,
            height: allocation.height,
        }
    }

    fn area(&self) -> GdkRectangle {
        self.scene.toplevel().allocation()
    }

    /// The popover's own native window position, as the X server's last configure has it.
    fn native_position(&self, popover: &Popover) -> (i32, i32) {
        let (x, y) = self
            .scene
            .runtime
            .context()
            .wait_future(own_window(popover).get_position(), SETTLE_DEADLINE)
            .expect("position query finishes")
            .expect("position query succeeds");
        (x as i32, y as i32)
    }
}

fn sized_button(name: &str) -> Button {
    let button = Button::new(name);
    button
        .widget()
        .set_size_request(CONTENT_WIDTH, CONTENT_HEIGHT)
        .unwrap();
    button.widget().show().unwrap();
    button
}

fn own_window(popover: &Popover) -> GdkWindow {
    popover.widget().get_window().expect("realized popover")
}

fn natural_size(widget: &WidgetState) -> (i32, i32) {
    let (_, natural) = widget.get_preferred_size().unwrap();
    (natural.width, natural.height)
}

/// GTK's CLAMP, where the high bound wins when the bounds cross.
fn gtk_clamp(value: i32, low: i32, high: i32) -> i32 {
    if value > high {
        high
    } else if value < low {
        low
    } else {
        value
    }
}

/// popover_get_rect for a left-to-right popover on a side, against a window-space rectangle.
fn expected_rect(
    position: PopoverPosition,
    pointed: GdkRectangle,
    size: (i32, i32),
    area: GdkRectangle,
) -> GdkRectangle {
    let (width, height) = size;
    let centered_x = gtk_clamp(
        pointed.x + pointed.width / 2 - width / 2,
        0,
        area.width - width,
    );
    let centered_y = gtk_clamp(
        pointed.y + pointed.height / 2 - height / 2,
        0,
        area.height - height,
    );
    let (x, y) = match position {
        PopoverPosition::Top => (centered_x, pointed.y - height),
        PopoverPosition::Bottom => (
            centered_x,
            (pointed.y + pointed.height).min(area.height - height),
        ),
        PopoverPosition::Left => (pointed.x - width, centered_y),
        PopoverPosition::Right => (
            (pointed.x + pointed.width).min(area.width - width),
            centered_y,
        ),
    };
    GdkRectangle {
        x,
        y,
        width,
        height,
    }
}

/// Clicks the center of a widget through the native window it draws on.
fn click_in_own_window(widget: &WidgetState) {
    let window = widget.get_window().expect("realized widget");
    let allocation = widget.allocation();
    let x = (allocation.x + allocation.width / 2).to_string();
    let y = (allocation.y + allocation.height / 2).to_string();
    let id = window.native_window().id().to_string();
    let button = PRIMARY_BUTTON.to_string();
    xdotool(&["mousemove", "--window", &id, &x, &y, "click", &button]);
}

fn record_closed(popover: &Popover, log: &NameLog) {
    let sink = log.clone();
    popover.connect_closed(move |_| sink.push("closed"));
}

fn record_clicked(button: &Button, label: &str, log: &NameLog) {
    let sink = log.clone();
    let name = format!("{label}:clicked");
    button.connect_clicked(move |_| sink.push(&name)).unwrap();
}

#[test]
fn an_anchored_popover_is_a_child_of_the_window_with_its_own_child_window() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        let toplevel = scene.scene.toplevel();
        let (popover, inside) = scene.popover(PopoverPosition::Bottom);
        let widget = popover.widget();
        assert!(
            widget
                .container_parent()
                .is_some_and(|parent| same_widget(&parent, &toplevel)),
            "_gtk_window_add_popover parents the popover to the window"
        );
        assert!(same_widget(&widget.get_toplevel().unwrap(), &toplevel));
        assert!(same_widget(
            &inside.widget().get_toplevel().unwrap(),
            &toplevel
        ));
        let window = OwnedWidget::new(scene.scene.window.clone());
        assert!(
            window
                .all_children()
                .unwrap()
                .iter()
                .any(|child| same_widget(&child.widget_state(), &widget)),
            "forall with internals visits the popover"
        );
        assert!(
            !window
                .children()
                .unwrap()
                .iter()
                .any(|child| same_widget(&child.widget_state(), &widget)),
            "public foreach does not"
        );
        // The window is realized, so the hidden popover is realized with its own window.
        assert!(widget.get_realized() && !widget.get_mapped());
        let native = own_window(&popover);
        let parent = scene
            .scene
            .runtime
            .context()
            .wait_future(native.get_parent(), SETTLE_DEADLINE)
            .unwrap()
            .unwrap();
        let toplevel_id = toplevel.get_window().unwrap().native_window().id();
        assert!(
            matches!(&parent, Some(GdkWindowParent::Window(parent))
                if parent.native_window().id() == toplevel_id),
            "a child GdkWindow of the toplevel's window"
        );
        assert_ne!(native.native_window().id(), toplevel_id);
        assert!(!native.is_logically_viewable().unwrap());
        scene.popup(&popover);
        assert!(inside.widget().get_mapped());
        assert_eq!(
            inside
                .widget()
                .get_window()
                .map(|window| window.native_window().id()),
            Some(native.native_window().id()),
            "the content draws on the popover's window"
        );
        popover.popdown().unwrap();
        assert!(!widget.get_mapped() && !inside.widget().get_mapped());
        assert!(!native.is_logically_viewable().unwrap());
        assert!(widget.get_realized(), "popdown only unmaps");
    });
}

#[test]
fn the_window_places_the_popover_on_each_side_of_its_anchor() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        for position in [
            PopoverPosition::Bottom,
            PopoverPosition::Top,
            PopoverPosition::Left,
            PopoverPosition::Right,
        ] {
            let (popover, _) = scene.popover(position);
            scene.popup(&popover);
            let size = natural_size(&popover.widget());
            let expected = expected_rect(position, scene.anchor_rect(), size, scene.area());
            assert_eq!(popover.widget().allocation(), expected, "{position:?}");
            let placed = popover.allocation().expect("placed by the window");
            assert_eq!(placed.effective_position, position);
            assert!(
                scene
                    .scene
                    .settle_until(|| scene.native_position(&popover) == (expected.x, expected.y)),
                "{position:?}: the native window moves to the allocation"
            );
            popover.popdown().unwrap();
            popover.set_relative_to(None).unwrap();
        }
    });
}

#[test]
fn a_popover_flips_to_the_side_that_fits_and_clamps_into_the_window() {
    on_scenario_stack(|| {
        // Against the top left corner: Top and Left do not fit.
        let scene = FixedScene::open((EDGE, EDGE));
        let (popover, _) = scene.popover(PopoverPosition::Top);
        scene.popup(&popover);
        let size = natural_size(&popover.widget());
        let anchor = scene.anchor_rect();
        assert_eq!(
            popover.allocation().unwrap().effective_position,
            PopoverPosition::Bottom,
            "the opposite side fits"
        );
        let below = expected_rect(PopoverPosition::Bottom, anchor, size, scene.area());
        assert_eq!(popover.widget().allocation(), below);
        assert_eq!(
            below.x, 0,
            "centering would leave the window: clamped to its edge"
        );
        popover.popdown().unwrap();
        popover.set_position(PopoverPosition::Left).unwrap();
        scene.popup(&popover);
        assert_eq!(
            popover.allocation().unwrap().effective_position,
            PopoverPosition::Right
        );
        // The tail's depth moves to the width on the left and right sides (gtkpopover.c).
        let beside_size = natural_size(&popover.widget());
        assert_eq!(beside_size, (size.0 + TAIL_DEPTH, size.1 - TAIL_DEPTH));
        let beside = expected_rect(PopoverPosition::Right, anchor, beside_size, scene.area());
        assert_eq!(popover.widget().allocation(), beside);
        assert_eq!(beside.y, 0, "clamped to the top edge");
        popover.popdown().unwrap();
        // Against the bottom right corner the other way round.
        scene
            .fixed
            .move_child(
                scene.anchor_id,
                AREA_WIDTH - ANCHOR_WIDTH - EDGE,
                AREA_HEIGHT - ANCHOR_HEIGHT - EDGE,
            )
            .unwrap();
        assert!(
            scene
                .scene
                .settle_until(|| scene.anchor_rect().x > AREA_WIDTH / 2)
        );
        popover.set_position(PopoverPosition::Bottom).unwrap();
        scene.popup(&popover);
        let anchor = scene.anchor_rect();
        assert_eq!(
            popover.allocation().unwrap().effective_position,
            PopoverPosition::Top
        );
        let above = expected_rect(PopoverPosition::Top, anchor, size, scene.area());
        assert_eq!(popover.widget().allocation(), above);
        assert_eq!(
            above.x,
            scene.area().width - size.0,
            "clamped to the right edge"
        );
        popover.popdown().unwrap();
    });
}

#[test]
fn pointing_to_centers_the_popover_on_the_pointed_rectangle() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        let (popover, _) = scene.popover(PopoverPosition::Bottom);
        popover.set_pointing_to(Some(POINTED)).unwrap();
        scene.popup(&popover);
        let anchor = scene.anchor_rect();
        let pointed = GdkRectangle {
            x: anchor.x + POINTED.x,
            y: anchor.y + POINTED.y,
            ..POINTED
        };
        let size = natural_size(&popover.widget());
        let expected = expected_rect(PopoverPosition::Bottom, pointed, size, scene.area());
        assert_eq!(popover.widget().allocation(), expected);
        let placed = popover.allocation().unwrap();
        assert_eq!(
            (placed.pointing_to.x(), placed.pointing_to.y()),
            (i64::from(pointed.x), i64::from(pointed.y))
        );
        popover.popdown().unwrap();
    });
}

#[test]
fn a_real_click_reaches_the_popover_content_stacked_above_the_window_content() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        // A button with its own input window right below the anchor, under the popover.
        let below = sized_button("below");
        let anchor = scene.anchor_rect();
        scene
            .fixed
            .put(
                &OwnedWidget::new(below.clone()),
                anchor.x,
                anchor.y + anchor.height,
            )
            .unwrap();
        assert!(scene.scene.settle_until(|| below.widget().get_mapped()));
        let (popover, inside) = scene.popover(PopoverPosition::Bottom);
        popover.set_modal(false).unwrap();
        let log = NameLog::default();
        record_clicked(&inside, "inside", &log);
        record_clicked(&below, "below", &log);
        record_closed(&popover, &log);
        scene.popup(&popover);
        scene.scene.settle_for(QUIET_PERIOD);
        // The click lands where both overlap: the popover's window is stacked above.
        let point = scene.scene.center_of(&inside.widget());
        let below_area = below.widget().allocation();
        assert!(
            point.1 >= below_area.y && point.1 < below_area.y + below_area.height,
            "the content overlaps the button below"
        );
        click_in_own_window(&inside.widget());
        assert!(
            scene
                .scene
                .settle_until(|| log.count("inside:clicked") == 1)
        );
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(take(&log), ["inside:clicked"]);
        assert!(
            popover.widget().is_visible(),
            "a click inside keeps it open"
        );
        popover.popdown().unwrap();
        scene.scene.click(&below.widget());
        assert!(scene.scene.settle_until(|| log.count("below:clicked") == 1));
        assert_eq!(take(&log), ["closed", "below:clicked"]);
    });
}

#[test]
fn an_outside_click_closes_a_modal_popover_and_the_focus_returns() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        let other = Button::new("other");
        other.widget().show().unwrap();
        scene
            .fixed
            .put(&OwnedWidget::new(other.clone()), EDGE, EDGE)
            .unwrap();
        assert!(
            scene.scene.settle_until(
                || other.widget().get_mapped() && other.widget().allocation().width > 1
            )
        );
        assert!(other.widget().grab_focus().unwrap());
        let (popover, inside) = scene.popover(PopoverPosition::Bottom);
        let log = NameLog::default();
        record_closed(&popover, &log);
        record_clicked(&other, "other", &log);
        scene.popup(&popover);
        assert!(
            scene.scene.settle_until(|| inside.widget().has_focus()),
            "the modal popover focuses its first child"
        );
        assert!(
            scene
                .scene
                .window
                .get_focus()
                .is_some_and(|focus| same_widget(&focus.widget_state(), &inside.widget()))
        );
        assert!(popover.widget().has_grab().unwrap(), "modal popovers grab");
        scene.scene.click(&other.widget());
        assert!(scene.scene.settle_until(|| log.count("closed") == 1));
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            take(&log),
            ["closed"],
            "the grab keeps the click from the button"
        );
        assert!(!popover.widget().is_visible() && !popover.widget().get_mapped());
        assert!(!popover.widget().has_grab().unwrap());
        assert!(
            scene.scene.settle_until(|| other.widget().has_focus()),
            "the focus returns to the widget focused before"
        );
    });
}

#[test]
fn escape_closes_a_modal_popover_and_returns_the_focus() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        assert!(scene.anchor.widget().grab_focus().unwrap());
        let (popover, inside) = scene.popover(PopoverPosition::Top);
        let log = NameLog::default();
        record_closed(&popover, &log);
        scene.popup(&popover);
        assert!(scene.scene.settle_until(|| inside.widget().has_focus()));
        scene.scene.key("Escape");
        assert!(scene.scene.settle_until(|| log.count("closed") == 1));
        assert!(!popover.widget().get_mapped());
        assert!(
            scene
                .scene
                .settle_until(|| scene.anchor.widget().has_focus()),
            "the anchor gets the focus back"
        );
        // A second Escape reaches the window, not the closed popover.
        scene.scene.key("Escape");
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.count("closed"), 1);
    });
}

#[test]
fn a_shown_popover_follows_its_anchor_when_it_moves() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        let (popover, _) = scene.popover(PopoverPosition::Bottom);
        popover.set_modal(false).unwrap();
        scene.popup(&popover);
        let size = natural_size(&popover.widget());
        let before = popover.widget().allocation();
        let shift = ANCHOR_WIDTH;
        scene
            .fixed
            .move_child(scene.anchor_id, CENTER.0 + shift, CENTER.1 + shift)
            .unwrap();
        assert!(
            scene
                .scene
                .settle_until(|| popover.widget().allocation() != before),
            "the popover moves with its anchor"
        );
        let expected = expected_rect(
            PopoverPosition::Bottom,
            scene.anchor_rect(),
            size,
            scene.area(),
        );
        assert_eq!(popover.widget().allocation(), expected);
        assert_eq!(
            (expected.x - before.x, expected.y - before.y),
            (shift, shift)
        );
        assert!(
            scene
                .scene
                .settle_until(|| scene.native_position(&popover) == (expected.x, expected.y))
        );
        popover.popdown().unwrap();
    });
}

#[test]
fn hiding_the_anchor_pops_the_popover_down() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        let (popover, _) = scene.popover(PopoverPosition::Bottom);
        let log = NameLog::default();
        record_closed(&popover, &log);
        scene.popup(&popover);
        scene.anchor.widget().hide().unwrap();
        assert!(
            scene.scene.settle_until(|| !popover.widget().is_visible()),
            "_gtk_popover_parent_unmap closes the popover"
        );
        assert_eq!(take(&log), ["closed"]);
        assert!(!popover.widget().get_mapped());
        assert!(!popover.widget().has_grab().unwrap());
        assert!(
            popover
                .get_relative_to()
                .is_some_and(|relative| same_widget(&relative, &scene.anchor.widget())),
            "the anchor stays"
        );
        scene.anchor.widget().show().unwrap();
        assert!(
            scene
                .scene
                .settle_until(|| scene.anchor.widget().get_mapped())
        );
        scene.popup(&popover);
        popover.popdown().unwrap();
    });
}

#[test]
fn removing_or_destroying_the_anchor_takes_the_popover_out_of_the_window() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        let toplevel = scene.scene.toplevel();
        // An anchor outside any window: the popover has no parent until the anchor joins one.
        let late = Button::new("late");
        late.widget().show().unwrap();
        let popover = Popover::new(Some(&late.widget())).unwrap();
        popover.set_transitions_enabled(false).unwrap();
        assert!(popover.widget().container_parent().is_none());
        // gtk_popover_popup shows a popover outside any window (visible, never mapped; gtk-k10).
        popover.popup().unwrap();
        assert!(popover.widget().is_visible() && !popover.widget().get_mapped());
        popover.popdown().unwrap();
        assert!(!popover.widget().is_visible());
        let parent_log = NameLog::default();
        let sink = parent_log.clone();
        popover
            .widget()
            .connect_notify(Some("parent"), move |_| sink.push("notify::parent"));
        let id = scene
            .fixed
            .put(&OwnedWidget::new(late.clone()), EDGE, EDGE)
            .unwrap();
        assert!(
            popover
                .widget()
                .container_parent()
                .is_some_and(|parent| same_widget(&parent, &toplevel)),
            "hierarchy-changed of the anchor moves the popover into its window"
        );
        assert!(popover.widget().get_realized());
        assert_eq!(take(&parent_log), ["notify::parent"]);
        assert!(scene.scene.settle_until(|| late.widget().get_mapped()));
        popover.popup().unwrap();
        assert!(scene.scene.settle_until(|| popover.widget().get_mapped()));
        // Removing the anchor from the window unparents the popover again.
        scene.fixed.remove(id).unwrap();
        assert!(popover.widget().container_parent().is_none());
        assert!(!popover.widget().get_mapped() && !popover.widget().get_realized());
        assert!(
            !popover.widget().is_visible(),
            "the anchor's unmap closed it"
        );
        assert_eq!(take(&parent_log), ["notify::parent"]);
        // Destroying an anchor inside the window unrealizes and unparents the popover.
        let (anchored, _) = scene.popover(PopoverPosition::Bottom);
        scene.popup(&anchored);
        let native = own_window(&anchored);
        scene.anchor.widget().destroy();
        // relative-to keeps the destroyed anchor, as GTK (probe fin-last popanchor).
        assert!(
            anchored
                .get_relative_to()
                .is_some_and(|anchor| anchor.is_destroyed())
        );
        assert!(anchored.widget().container_parent().is_none());
        assert!(!anchored.widget().get_realized());
        assert!(native.is_destroyed(), "its native window is destroyed");
        assert!(
            !OwnedWidget::new(scene.scene.window.clone())
                .all_children()
                .unwrap()
                .iter()
                .any(|child| same_widget(&child.widget_state(), &anchored.widget())),
            "the window no longer tracks it"
        );
    });
}

#[test]
fn a_popover_menu_model_button_click_runs_and_closes_the_menu() {
    on_scenario_stack(|| {
        let scene = FixedScene::open(CENTER);
        let menu = PopoverMenu::new().unwrap();
        menu.set_transitions_enabled(false).unwrap();
        menu.set_relative_to(Some(&scene.anchor.widget())).unwrap();
        menu.set_position(PopoverPosition::Bottom).unwrap();
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let first = ModelButton::new().unwrap();
        first
            .set_property("text", ModelButtonValue::Text(Some("First".to_owned())))
            .unwrap();
        first.widget().show().unwrap();
        column.add(OwnedWidget::new(first.clone())).unwrap();
        column.widget().show().unwrap();
        menu.add(OwnedWidget::new(column)).unwrap();
        let log = NameLog::default();
        record_closed(&menu, &log);
        record_clicked(&first.button(), "first", &log);
        menu.popup().unwrap();
        assert!(
            scene.scene.settle_until(
                || first.widget().get_mapped() && first.widget().allocation().width > 1
            )
        );
        assert!(
            menu.widget()
                .container_parent()
                .is_some_and(|parent| same_widget(&parent, &scene.scene.toplevel()))
        );
        scene.scene.settle_for(QUIET_PERIOD);
        click_in_own_window(&first.widget());
        assert!(scene.scene.settle_until(|| log.count("closed") == 1));
        // GtkButton clicked is RUN_FIRST: the class handler pops down before user handlers.
        assert_eq!(
            take(&log),
            ["closed", "first:clicked"],
            "gtk_model_button_clicked pops the enclosing popover down"
        );
        assert!(!menu.widget().get_mapped());
    });
}

#[test]
fn a_menu_button_with_use_popover_opens_its_model_and_an_item_click_activates() {
    on_scenario_stack(|| {
        let environment = ActionEnvironment::default();
        let open = Action::new(&environment, "open", Some("Open"), None, None).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        open.connect_activate(move |_| sink.push("open:activate"));
        let item = |label: &str, action: Option<Action>| ApplicationMenuItem {
            label: label.to_owned(),
            action,
            submenu: None,
        };
        let model = ApplicationMenu::new(
            Some("gap-menu"),
            vec![item("Open", Some(open.clone())), item("Close", None)],
        )
        .unwrap();
        let button = MenuButton::new();
        button.set_caption("menu").unwrap();
        assert!(button.get_use_popover(), "GTK default TRUE");
        button.set_menu_model(Some(&model)).unwrap();
        let popover = button.get_popover().expect("use-popover builds a popover");
        popover.set_transitions_enabled(false).unwrap();
        // Room below the button, where the Down direction puts the popover.
        let room = sized_button("room");
        room.widget()
            .set_size_request(AREA_WIDTH, AREA_HEIGHT)
            .unwrap();
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        column.add(OwnedWidget::new(button.clone())).unwrap();
        column.add(OwnedWidget::new(room)).unwrap();
        let scene = Scene::open(&OwnedWidget::new(column));
        scene.focus_native();
        assert!(
            popover
                .widget()
                .container_parent()
                .is_some_and(|parent| same_widget(&parent, &scene.toplevel())),
            "the popover joins the window with its button"
        );
        record_closed(&popover, &log);
        scene.click(&button.widget());
        assert!(scene.settle_until(|| button.body().is_active() && popover.widget().get_mapped()));
        assert_eq!(
            popover.allocation().unwrap().effective_position,
            PopoverPosition::Bottom,
            "direction Down"
        );
        assert!(popover.model_stack().is_some(), "the model builds a stack");
        let first = first_model_button(&popover).expect("the model's first row");
        assert!(matches!(
            first.get_property("text"),
            Ok(ModelButtonValue::Text(Some(text))) if text == "Open"
        ));
        assert!(
            scene.settle_until(
                || first.widget().get_mapped() && first.widget().allocation().width > 1
            )
        );
        scene.settle_for(QUIET_PERIOD);
        record_clicked(&first.button(), "row", &log);
        click_in_own_window(&first.widget());
        assert!(scene.settle_until(|| log.count("closed") == 1));
        scene.settle_for(QUIET_PERIOD);
        // The class handler pops down first; the row's action handler was connected before ours.
        assert_eq!(
            take(&log),
            ["closed", "open:activate", "row:clicked"],
            "{:?}",
            popover.take_model_error().map(|error| error.to_string())
        );
        assert!(
            scene.settle_until(|| !button.body().is_active()),
            "the closed popover releases the toggle"
        );
    });
}

/// The first ModelButton row a model popover built.
fn first_model_button(popover: &Popover) -> Option<ModelButton> {
    let mut pending = vec![OwnedWidget::new(popover.clone())];
    while let Some(object) = pending.pop() {
        if let Some(button) = object.downcast_ref::<ModelButton>() {
            return Some(button.clone());
        }
        let children = object.all_children().unwrap_or_default();
        pending.extend(children.into_iter().rev());
    }
    None
}

/// A window column with an optional menu bar above a focusable button, focused.
struct AccelScene {
    menus: MenuScene,
    bar: Option<MenuBar>,
    focus: Button,
}

impl AccelScene {
    fn open(with_bar: bool) -> Self {
        let menus = MenuScene::open();
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let bar = with_bar.then(|| {
            let bar = MenuBar::new(&menus.menus);
            for label in ["File", "Edit"] {
                let top = append_item(&bar.shell(), label);
                let submenu = menus.new_menu();
                append_item(&submenu.shell(), &format!("{label} one"));
                top.set_submenu(Some(&submenu)).unwrap();
            }
            column.add(OwnedWidget::new(bar.clone())).unwrap();
            bar
        });
        let focus = Button::new("focus");
        column.add(OwnedWidget::new(focus.clone())).unwrap();
        menus
            .scene
            .window
            .set_child(Some(&OwnedWidget::new(column)))
            .unwrap();
        menus.scene.toplevel().show_all().unwrap();
        assert!(menus.scene.settle_until(|| focus.widget().get_mapped()
            && bar.as_ref().is_none_or(|bar| bar.widget().get_mapped())));
        menus.scene.focus_native();
        assert!(focus.widget().grab_focus().unwrap());
        Self { menus, bar, focus }
    }

    /// Records key presses reaching the focus button as "focus:<keyval>".
    fn record_focus_keys(&self, log: &NameLog) {
        let sink = log.clone();
        self.focus
            .widget()
            .connect_specific_event(WidgetEventKind::KeyPress, move |event| {
                sink.push(&format!("focus:{:?}", event.event.get_keyval()));
                false
            })
            .unwrap();
    }

    fn selected(&self) -> Option<String> {
        let bar = self.bar.as_ref()?;
        bar.shell().get_selected_item()?;
        Some(crate::deep_d05_harness::selected_label(&bar.shell()))
    }
}

#[test]
fn f10_selects_the_first_menu_bar_item_and_without_a_bar_reaches_the_focus_widget() {
    on_scenario_stack(|| {
        let scene = AccelScene::open(true);
        let log = NameLog::default();
        scene.record_focus_keys(&log);
        press_plain_key("F10");
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| scene.selected().as_deref() == Some("File")),
            "gtk_window_activate_menubar selects the first item"
        );
        let bar = scene.bar.as_ref().unwrap();
        assert!(bar.shell().is_active());
        assert!(log.names().is_empty(), "the window consumed F10");
        scene.menus.scene.key("Escape");
        assert!(scene.menus.scene.settle_until(|| !bar.shell().is_active()));
        drop(scene);

        let plain = AccelScene::open(false);
        let log = NameLog::default();
        plain.record_focus_keys(&log);
        press_plain_key("F10");
        assert!(
            plain
                .menus
                .scene
                .settle_until(|| log.count("focus:Some(65479)") == 1),
            "without a menu bar F10 goes on to the focus widget: {:?}",
            log.names()
        );
    });
}

#[test]
fn the_gtk_menu_bar_accel_setting_rebinds_or_disables_the_key() {
    on_scenario_stack(|| {
        let scene = AccelScene::open(true);
        let settings = scene
            .menus
            .scene
            .toplevel()
            .bound_settings()
            .unwrap()
            .expect("gtk_init binds the screen settings");
        assert_eq!(
            settings.get(MENU_BAR_ACCEL).unwrap(),
            SettingValue::Text(Some("F10".to_owned())),
            "GTK default"
        );
        settings
            .set_property(
                MENU_BAR_ACCEL,
                SettingValue::Text(Some(REBOUND_ACCEL.to_owned())),
            )
            .unwrap();
        let bar = scene.bar.as_ref().unwrap();
        press_plain_key("F10");
        scene.menus.scene.settle_for(QUIET_PERIOD);
        assert!(!bar.shell().is_active(), "F10 is no longer the accelerator");
        scene.menus.scene.key(REBOUND_CHORD);
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| scene.selected().as_deref() == Some("File"))
        );
        scene.menus.scene.key("Escape");
        assert!(scene.menus.scene.settle_until(|| !bar.shell().is_active()));
        // An empty accelerator disables the binding.
        settings
            .set_property(MENU_BAR_ACCEL, SettingValue::Text(Some(String::new())))
            .unwrap();
        scene.menus.scene.key(REBOUND_CHORD);
        press_plain_key("F10");
        scene.menus.scene.settle_for(QUIET_PERIOD);
        assert!(!bar.shell().is_active());
    });
}
