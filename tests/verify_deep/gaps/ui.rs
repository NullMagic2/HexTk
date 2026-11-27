//! Module: hex_toolkit.tests.verify_deep.gaps.ui
//! Purpose: Verify GTK 3.24 popover tails (size, arrow pixels per side, frame gap, window and
//! input shape), parent_scrollable hiding and the nearest-GtkWindow parent (a local plug); the
//! release ending an Entry icon drag and the icon cursors; is_drawable offscreen; keyboard
//! tooltips placed at the focus widget; UiManager, print and recent sources on the default loop.
//! Created: 2026-11-18
//! Architecture: Xvfb scenes reuse the d01 Scene (gtk_init, XTEST through xdotool, bounded
//! settling with plain context iterations, so the default loop runs as under gtk_main). Pixels
//! come from the toplevel's server image; offscreen cases render an OffscreenWindow.

use crate::deep_d01_harness::{
    PRIMARY_BUTTON, QUIET_PERIOD, SETTLE_DEADLINE, Scene, named_event_box, trace_signal, xdotool,
};
use crate::fixture::{NameLog, bind_text_services, on_scenario_stack, same_widget};
use hex_toolkit::action::{ActionCallbackData, ActionEntry, ActionEnvironment, ActionGroup};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::entry::{Entry, EntryIconPosition};
use hex_toolkit::fixed::Fixed;
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions, GdkDragPhase};
use hex_toolkit::gdk_window::{GdkWindow, GdkWindowParent};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::popover::{Popover, PopoverPosition};
use hex_toolkit::printing::{PrintAction, PrintError, PrintOperation, PrintResult};
use hex_toolkit::recent::{RecentControlError, RecentData, RecentEnvironment};
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::selection_data::SharedTargetList;
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::tool_item::ToolEnvironment;
use hex_toolkit::widget::{Button, Label, WidgetEventKind, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;
use hex_toolkit::x11::X11WindowGeometry;
use hex_toolkit::xembed::{Plug, Socket};
use hex_toolkit::{UiManager, context::MainContext};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// gtkpopover.c TAIL_HEIGHT and TAIL_GAP_WIDTH.
const TAIL_HEIGHT: i32 = 12;
const TAIL_GAP_WIDTH: i32 = 24;
/// The Fixed area holding the anchors, and the anchor's place and size in it.
const AREA_WIDTH: i32 = 420;
const AREA_HEIGHT: i32 = 320;
const ANCHOR_AT: (i32, i32) = (180, 140);
const ANCHOR_WIDTH: i32 = 60;
const ANCHOR_HEIGHT: i32 = 30;
/// The popover content's size request.
const CONTENT_WIDTH: i32 = 100;
const CONTENT_HEIGHT: i32 = 50;
/// Popover CSS: border plus padding make a 5 px frame, the radius a 4 px corner.
const FRAME_BORDER: i32 = 2;
const FRAME_PADDING: i32 = 3;
const FRAME_RADIUS: i32 = 4;
const POPOVER_CSS: &str = "popover { background-color: #ff0000; border: 2px solid #0000ff; \
    padding: 3px; margin: 0; border-radius: 0; }";
const ROUNDED_POPOVER_CSS: &str = "popover { border: 2px solid #0000ff; padding: 3px; \
    margin: 0; border-radius: 4px; }";
const WINDOW_CSS: &str = "window { background-color: #00ff00; }";
const RED: RgbaPixel = RgbaPixel {
    red: u8::MAX,
    green: 0,
    blue: 0,
    alpha: u8::MAX,
};
const BLUE: RgbaPixel = RgbaPixel {
    red: 0,
    green: 0,
    blue: u8::MAX,
    alpha: u8::MAX,
};
/// How far inside the tip a sample stays clear of the antialiased slanted edges.
const TIP_DEPTH: i32 = 8;
/// A sample beside the tail, inside the window's tail strip but outside the arrow.
const BESIDE_TAIL: i32 = 20;
const BESIDE_DEPTH: i32 = 4;
/// An event box under the tail strip, left of the arrow of a Bottom popover.
const UNDER_AT: (i32, i32) = (158, 172);
const UNDER_SIZE: (i32, i32) = (30, 8);
/// The scrolled view and its tall content.
const VIEW_WIDTH: i32 = 300;
const VIEW_HEIGHT: i32 = 200;
const FILLER_HEIGHT: i32 = 600;
const SCROLL_STEP: f64 = 10.0;
/// tooltip anchor padding of gtk_tooltip_position without a pointer device.
const TOOLTIP_PADDING: i32 = 4;
const FIRST_AT: (i32, i32) = (200, 40);
const SECOND_AT: (i32, i32) = (200, 120);
const CHANGED_TIP: &str = "second, changed";
/// A root point beyond the scene toplevel on the 1280x1024 Xvfb screen.
const POINTER_AWAY: (i32, i32) = (1200, 1000);
/// A toplevel point away from both tooltip buttons.
const POINTER_REST: (i32, i32) = (10, 10);
const ICON_SIDE: u32 = 16;
const ENTRY_WIDTH: i32 = 200;
const DRAG_TRAVEL: i32 = 24;
const CENTER_DIVISOR: i32 = 2;
const SQUARE: i32 = 20;
const MENU_UI: &str = "<ui><menubar name='MenuBar'><menu action='FileMenu'>\
    <menuitem action='quit'/></menu></menubar></ui>";
const MORE_UI: &str = "<ui><menubar name='MenuBar'><menu action='FileMenu'>\
    <menuitem action='open'/></menu></menubar></ui>";
const RECENT_URI: &str = "file:///gap-ui/recent.txt";
const RECENT_MIME: &str = "text/plain";
const RECENT_APP: &str = "gap-ui";
const RECENT_EXEC: &str = "gap-ui %u";

fn owned<T: hex_toolkit::widget_object::WidgetObject + Clone>(widget: &T) -> OwnedWidget {
    OwnedWidget::new(widget.clone())
}

fn add_css(widget: &WidgetState, css: &str) {
    let sheet = CssStylesheet::parse(css, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
    widget
        .get_style_context()
        .unwrap()
        .add_provider(Arc::new(sheet));
}

fn sized(widget: &WidgetState, width: i32, height: i32) {
    widget.set_size_request(width, height).unwrap();
    widget.show().unwrap();
}

fn wait<T>(scene: &Scene, future: impl std::future::Future<Output = T>) -> T {
    scene
        .runtime
        .context()
        .wait_future(future, SETTLE_DEADLINE)
        .expect("native request finishes")
}

/// The toplevel's server image (popover windows included where they are shaped in).
fn toplevel_image(scene: &Scene) -> CpuSurface {
    let window = scene.toplevel().get_window().unwrap();
    let allocation = scene.toplevel().allocation();
    let whole = X11WindowGeometry {
        x: 0,
        y: 0,
        width: allocation.width as u16,
        height: allocation.height as u16,
    };
    wait(scene, window.read_image(whole)).unwrap()
}

/// Exposes the toplevel and a child window and paints them now, without waiting for the
/// frame clock's next paint.
fn repaint(scene: &Scene, child: &GdkWindow) {
    let toplevel = scene.toplevel().get_window().unwrap();
    for window in [&toplevel, child] {
        wait(scene, window.invalidate_rect(None, true)).unwrap();
        wait(scene, window.process_updates(true)).unwrap();
    }
}

fn pixel_at(image: &CpuSurface, point: (i32, i32)) -> RgbaPixel {
    image.pixel(point.0 as u32, point.1 as u32).unwrap()
}

/// A shown toplevel whose content is a Fixed holding the anchor button, green window CSS.
struct TailScene {
    scene: Scene,
    anchor: Button,
}

impl TailScene {
    fn open() -> Self {
        let fixed = Fixed::new();
        sized(&fixed.widget(), AREA_WIDTH, AREA_HEIGHT);
        let anchor = Button::new("anchor");
        sized(&anchor.widget(), ANCHOR_WIDTH, ANCHOR_HEIGHT);
        fixed
            .put(&owned(&anchor), ANCHOR_AT.0, ANCHOR_AT.1)
            .unwrap();
        let scene = Scene::open(&owned(&fixed));
        add_css(&scene.toplevel(), WINDOW_CSS);
        Self { scene, anchor }
    }

    /// A non-modal red popover on the anchor around a sized transparent button.
    fn popover(&self, position: PopoverPosition) -> Popover {
        let popover = Popover::new(Some(&self.anchor.widget())).unwrap();
        popover.set_transitions_enabled(false).unwrap();
        popover.set_modal(false).unwrap();
        popover.set_position(position).unwrap();
        add_css(&popover.widget(), POPOVER_CSS);
        let inside = Button::new("inside");
        sized(&inside.widget(), CONTENT_WIDTH, CONTENT_HEIGHT);
        popover.set_child(Some(&owned(&inside))).unwrap();
        popover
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

    fn anchor_rect(&self) -> GdkRectangle {
        let (x, y) = self.scene.point_in(&self.anchor.widget(), 0, 0);
        GdkRectangle {
            x,
            y,
            width: ANCHOR_WIDTH,
            height: ANCHOR_HEIGHT,
        }
    }
}

fn own_window(popover: &Popover) -> GdkWindow {
    popover.widget().get_window().expect("realized popover")
}

/// Window points of one tail: inside near the tip, beside the arrow in the tail strip, on the
/// frame border inside the gap, and on the same border away from the gap.
struct TailSamples {
    inside: (i32, i32),
    beside: (i32, i32),
    gap: (i32, i32),
    border: (i32, i32),
}

fn tail_samples(
    position: PopoverPosition,
    popover: GdkRectangle,
    anchor: GdkRectangle,
) -> TailSamples {
    let tip_x = anchor.x + anchor.width / CENTER_DIVISOR;
    let tip_y = anchor.y + anchor.height / CENTER_DIVISOR;
    let right = popover.x + popover.width - 1;
    let bottom = popover.y + popover.height - 1;
    match position {
        PopoverPosition::Bottom => TailSamples {
            inside: (tip_x, popover.y + TIP_DEPTH),
            beside: (tip_x + BESIDE_TAIL, popover.y + BESIDE_DEPTH),
            gap: (tip_x, popover.y + TAIL_HEIGHT),
            border: (popover.x + FRAME_PADDING, popover.y + TAIL_HEIGHT),
        },
        PopoverPosition::Top => TailSamples {
            inside: (tip_x, bottom - TIP_DEPTH),
            beside: (tip_x + BESIDE_TAIL, bottom - BESIDE_DEPTH),
            gap: (tip_x, bottom - TAIL_HEIGHT),
            border: (popover.x + FRAME_PADDING, bottom - TAIL_HEIGHT),
        },
        PopoverPosition::Right => TailSamples {
            inside: (popover.x + TIP_DEPTH, tip_y),
            beside: (popover.x + BESIDE_DEPTH, tip_y + BESIDE_TAIL),
            gap: (popover.x + TAIL_HEIGHT, tip_y),
            border: (popover.x + TAIL_HEIGHT, popover.y + FRAME_PADDING),
        },
        PopoverPosition::Left => TailSamples {
            inside: (right - TIP_DEPTH, tip_y),
            beside: (right - BESIDE_DEPTH, tip_y + BESIDE_TAIL),
            gap: (right - TAIL_HEIGHT, tip_y),
            border: (right - TAIL_HEIGHT, popover.y + FRAME_PADDING),
        },
    }
}

#[test]
fn a_popover_requests_room_for_its_tail_frame_and_minimal_size() {
    on_scenario_stack(|| {
        let anchor = Button::new("anchor");
        let popover = Popover::new(Some(&anchor.widget())).unwrap();
        add_css(&popover.widget(), ROUNDED_POPOVER_CSS);
        // HexTk measures hidden widgets as empty; a non-modal popover shows without a window.
        popover.set_modal(false).unwrap();
        popover.widget().show().unwrap();
        let frame = FRAME_BORDER + FRAME_PADDING;
        // An empty popover is at least 2 * radius wide, plus the tail's base across it.
        let empty = |position| {
            popover.set_position(position).unwrap();
            popover.widget().queue_resize().unwrap();
            let (minimum, _) = popover.widget().get_preferred_size().unwrap();
            (minimum.width, minimum.height)
        };
        let corners = 2 * FRAME_RADIUS;
        assert_eq!(
            empty(PopoverPosition::Bottom),
            (
                corners + TAIL_GAP_WIDTH + 2 * frame,
                corners + 2 * frame + TAIL_HEIGHT
            ),
            "vertical sides: the tail's depth on the height, its base across the width"
        );
        assert_eq!(
            empty(PopoverPosition::Left),
            (
                corners + 2 * frame + TAIL_HEIGHT,
                corners + TAIL_GAP_WIDTH + 2 * frame
            ),
            "horizontal sides swap the axes"
        );
        let content = Button::new("content");
        sized(&content.widget(), CONTENT_WIDTH, CONTENT_HEIGHT);
        popover.set_child(Some(&owned(&content))).unwrap();
        popover.set_position(PopoverPosition::Top).unwrap();
        popover.widget().queue_resize().unwrap();
        let (_, natural) = popover.widget().get_preferred_size().unwrap();
        assert_eq!(
            (natural.width, natural.height),
            (
                CONTENT_WIDTH + 2 * frame,
                CONTENT_HEIGHT + 2 * frame + TAIL_HEIGHT
            )
        );
        let width = popover
            .widget()
            .get_preferred_width_for_height(CONTENT_HEIGHT + 2 * frame + TAIL_HEIGHT)
            .unwrap();
        assert_eq!(width.natural, CONTENT_WIDTH + 2 * frame);
    });
}

#[test]
fn each_side_draws_its_arrow_with_the_frame_gap_under_xvfb() {
    on_scenario_stack(|| {
        let scene = TailScene::open();
        for position in [
            PopoverPosition::Bottom,
            PopoverPosition::Top,
            PopoverPosition::Right,
            PopoverPosition::Left,
        ] {
            let popover = scene.popover(position);
            scene.popup(&popover);
            let allocation = popover.widget().allocation();
            let samples = tail_samples(position, allocation, scene.anchor_rect());
            repaint(&scene.scene, &own_window(&popover));
            assert!(
                scene
                    .scene
                    .settle_until(|| pixel_at(&toplevel_image(&scene.scene), samples.inside)
                        == RED),
                "{position:?}: the arrow is filled with the popover background"
            );
            let image = toplevel_image(&scene.scene);
            assert_ne!(
                pixel_at(&image, samples.beside),
                RED,
                "{position:?}: beside the arrow the tail strip is not painted"
            );
            assert_eq!(
                pixel_at(&image, samples.gap),
                RED,
                "{position:?}: the border opens over the tail's base"
            );
            assert_eq!(
                pixel_at(&image, samples.border),
                BLUE,
                "{position:?}: the border stays away from the gap"
            );
            popover.popdown().unwrap();
            popover.widget().destroy();
        }
    });
}

#[test]
fn the_tail_shape_lets_clicks_beside_the_arrow_reach_the_window_below() {
    on_scenario_stack(|| {
        let fixed = Fixed::new();
        sized(&fixed.widget(), AREA_WIDTH, AREA_HEIGHT);
        let anchor = Button::new("anchor");
        sized(&anchor.widget(), ANCHOR_WIDTH, ANCHOR_HEIGHT);
        fixed
            .put(&owned(&anchor), ANCHOR_AT.0, ANCHOR_AT.1)
            .unwrap();
        let under = named_event_box("under", UNDER_SIZE.0, UNDER_SIZE.1);
        under.widget().show().unwrap();
        fixed.put(&owned(&under), UNDER_AT.0, UNDER_AT.1).unwrap();
        let scene = TailScene {
            scene: Scene::open(&owned(&fixed)),
            anchor,
        };
        let log = NameLog::default();
        trace_signal(
            &under.widget(),
            "under",
            &[WidgetEventKind::ButtonPress],
            &log,
        );
        let popover = scene.popover(PopoverPosition::Bottom);
        scene.popup(&popover);
        let allocation = popover.widget().allocation();
        let under_point = scene.scene.center_of(&under.widget());
        assert!(
            under_point.1 >= allocation.y && under_point.1 < allocation.y + TAIL_HEIGHT,
            "the event box lies under the popover's tail strip: {allocation:?} {under_point:?}"
        );
        assert!(
            wait(&scene.scene, own_window(&popover).is_shaped()).unwrap(),
            "gtk_popover_update_shape shapes the popover window"
        );
        scene.scene.click_at(under_point, PRIMARY_BUTTON);
        assert!(
            scene.scene.settle_until(|| log.len() == 1),
            "the shape passes the click through: {:?}",
            log.names()
        );
        assert_eq!(log.names(), ["under:button-press-event"]);
        assert!(popover.widget().get_mapped(), "a non-modal popover stays");
    });
}

#[test]
fn scrolling_the_anchor_away_hides_the_popover_and_back_shows_it() {
    on_scenario_stack(|| {
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let anchor = Button::new("anchor");
        sized(&anchor.widget(), ANCHOR_WIDTH, ANCHOR_HEIGHT);
        column.add(owned(&anchor)).unwrap();
        let filler = Label::new("filler");
        sized(&filler.widget(), ANCHOR_WIDTH, FILLER_HEIGHT);
        column.add(owned(&filler)).unwrap();
        column.widget().show().unwrap();
        let scrolled = ScrolledWindow::new().unwrap();
        scrolled.add(owned(&column)).unwrap();
        sized(&scrolled.widget(), VIEW_WIDTH, VIEW_HEIGHT);
        let scene = Scene::open(&owned(&scrolled));
        let popover = Popover::new(Some(&anchor.widget())).unwrap();
        popover.set_transitions_enabled(false).unwrap();
        popover.set_modal(false).unwrap();
        popover.set_position(PopoverPosition::Bottom).unwrap();
        let inside = Button::new("inside");
        sized(&inside.widget(), CONTENT_WIDTH, CONTENT_HEIGHT);
        popover.set_child(Some(&owned(&inside))).unwrap();
        popover.popup().unwrap();
        assert!(scene.settle_until(|| popover.widget().get_mapped()));
        let start = popover.widget().allocation();
        let adjustment = scrolled.vadjustment();
        assert!(scene.settle_until(|| adjustment.get_upper() > adjustment.get_page_size()));
        adjustment.set_value(SCROLL_STEP).unwrap();
        assert!(
            scene.settle_until(|| popover.widget().allocation().y == start.y - SCROLL_STEP as i32),
            "a scroll inside the view moves the popover with its anchor: {:?}",
            popover.widget().allocation()
        );
        assert!(popover.widget().is_child_visible() && popover.widget().get_mapped());
        adjustment.set_value(f64::from(FILLER_HEIGHT)).unwrap();
        assert!(
            scene.settle_until(|| !popover.widget().get_mapped()),
            "the pointed rectangle scrolled out of the view hides the popover"
        );
        assert!(!popover.widget().is_child_visible());
        assert!(
            popover.widget().is_visible(),
            "it is still shown, only not child-visible"
        );
        adjustment.set_value(0.0).unwrap();
        assert!(
            scene.settle_until(|| popover.widget().get_mapped()),
            "scrolling back shows it again"
        );
        assert!(popover.widget().is_child_visible());
        assert_eq!(popover.widget().allocation(), start);
        assert!(popover.take_error().is_none());
    });
}

#[test]
fn a_popover_inside_a_local_plug_is_the_plug_windows_child_placed_in_it() {
    on_scenario_stack(|| {
        let socket = Socket::new();
        sized(&socket.widget(), AREA_WIDTH, AREA_HEIGHT);
        let scene = Scene::open(&owned(&socket));
        let socket_id = socket.get_id().unwrap();
        let plug = Plug::new(&scene.runtime.window_environment(), socket_id).unwrap();
        assert!(plug.get_embedded());
        let fixed = Fixed::new();
        sized(&fixed.widget(), AREA_WIDTH, AREA_HEIGHT);
        let anchor = Button::new("anchor");
        sized(&anchor.widget(), ANCHOR_WIDTH, ANCHOR_HEIGHT);
        fixed
            .put(&owned(&anchor), ANCHOR_AT.0, ANCHOR_AT.1)
            .unwrap();
        plug.window().set_child(Some(&owned(&fixed))).unwrap();
        bind_text_services(&plug.widget());
        plug.widget().show_all().unwrap();
        assert!(scene.settle_until(|| anchor.widget().get_mapped()));
        assert!(
            scene.settle_until(|| anchor.widget().allocation().width == ANCHOR_WIDTH),
            "the plug's content is allocated"
        );
        let popover = Popover::new(Some(&anchor.widget())).unwrap();
        popover.set_transitions_enabled(false).unwrap();
        popover.set_modal(false).unwrap();
        popover.set_position(PopoverPosition::Bottom).unwrap();
        let inside = Button::new("inside");
        sized(&inside.widget(), CONTENT_WIDTH, CONTENT_HEIGHT);
        popover.set_child(Some(&owned(&inside))).unwrap();
        let parent = popover
            .widget()
            .container_parent()
            .expect("a window adopts it");
        assert!(
            same_widget(&parent, &plug.widget()),
            "the nearest GtkWindow is the plug, not the socket's toplevel"
        );
        assert!(!same_widget(&parent, &scene.toplevel()));
        popover.popup().unwrap();
        assert!(
            scene.settle_until(|| popover.widget().get_mapped()
                && own_window(&popover)
                    .is_logically_viewable()
                    .unwrap_or(false)),
            "{:?}",
            popover.take_error()
        );
        let native_parent = wait(&scene, own_window(&popover).get_parent()).unwrap();
        let plug_id = plug.get_id().unwrap();
        assert!(
            matches!(&native_parent, Some(GdkWindowParent::Window(window))
                if window.native_window().id() == plug_id),
            "the popover window is a child of the plug's window"
        );
        // Placed by the plug's popover pass under its anchor, in the plug's coordinates.
        let (x, y) = anchor
            .widget()
            .translate_coordinates(&plug.widget(), 0, ANCHOR_HEIGHT)
            .unwrap()
            .unwrap();
        let allocation = popover.widget().allocation();
        assert_eq!(allocation.y, y, "the tip touches the anchor's bottom");
        assert_eq!(
            allocation.x + allocation.width / CENTER_DIVISOR,
            x + ANCHOR_WIDTH / CENTER_DIVISOR,
            "centered under the anchor"
        );
        assert!(
            wait(&scene, own_window(&popover).is_shaped()).unwrap(),
            "the popover window in the plug is shaped too"
        );
        popover.popdown().unwrap();
        assert!(!popover.widget().get_mapped());
    });
}

fn icon_pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, RED).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn entry_scene(entry: &Entry) -> Scene {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    entry.widget().set_size_request(ENTRY_WIDTH, -1).unwrap();
    column.add(owned(entry)).unwrap();
    column.add(owned(&Button::new("other"))).unwrap();
    Scene::open(&owned(&column))
}

fn icon_center(scene: &Scene, entry: &Entry, position: EntryIconPosition) -> (i32, i32) {
    let area = entry.allocated_icon_area(position).unwrap();
    scene.point_in(
        &entry.widget(),
        area.x + area.width / CENTER_DIVISOR,
        area.y + area.height / CENTER_DIVISOR,
    )
}

#[test]
fn the_release_ending_an_icon_drag_ends_the_drag_not_the_icon_press() {
    on_scenario_stack(|| {
        use EntryIconPosition::Primary;
        let entry = Entry::new("drag me").unwrap();
        entry.set_icon_from_pixbuf(Primary, Some(icon_pixels()));
        let targets = SharedTargetList::new(&[]);
        targets.add_text_targets(0, None).unwrap();
        entry.set_icon_drag_source(
            Primary,
            Some(&targets),
            GdkDragActions::new([GdkDragAction::Copy]),
        );
        let scene = entry_scene(&entry);
        let log = NameLog::default();
        let sink = log.clone();
        entry.connect_icon_button(move |event| {
            let phase = if event.pressed { "press" } else { "release" };
            sink.push(&format!("icon-{phase}"));
        });
        let context = Rc::new(RefCell::new(None));
        let (sink, slot) = (log.clone(), context.clone());
        entry
            .widget()
            .connect_drag_begin(move |event| {
                sink.push("drag-begin");
                slot.replace(Some(event.context.clone()));
            })
            .unwrap();
        let sink = log.clone();
        entry
            .widget()
            .connect_drag_end(move |_| sink.push("drag-end"))
            .unwrap();
        let start = icon_center(&scene, &entry, Primary);
        scene.press_at(start, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() == 1), "{:?}", log.names());
        scene.move_to((start.0 + DRAG_TRAVEL / CENTER_DIVISOR, start.1));
        scene.move_to((start.0 + DRAG_TRAVEL, start.1));
        assert!(
            scene.settle_until(|| log.count("drag-begin") == 1),
            "{:?} {:?}",
            log.names(),
            entry.take_interaction_error()
        );
        scene.release(PRIMARY_BUTTON);
        assert!(
            scene.settle_until(|| log.count("drag-end") == 1),
            "the grabbed release ends the drag: {:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            log.names(),
            ["icon-press", "drag-begin", "drag-end"],
            "GTK's drag grab takes the release, so no icon-release"
        );
        let phase = context
            .borrow()
            .as_ref()
            .map(|context| context.native().phase());
        assert!(
            phase.is_some_and(|phase| phase != GdkDragPhase::Dragging),
            "{phase:?}"
        );
        assert_eq!(entry.get_text().unwrap(), "drag me");
        // The icon is not left pressed: a plain click emits press then release again.
        log.clear();
        scene.click_at(start, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() == 2), "{:?}", log.names());
        assert_eq!(log.names(), ["icon-press", "icon-release"]);
    });
}

/// The cursor name of the entry's input window at a window rectangle, if any.
fn input_cursor(scene: &Scene, geometry: GdkRectangle) -> Option<String> {
    let parent = scene.toplevel().get_window().unwrap();
    let children = wait(scene, parent.get_children()).unwrap();
    let window = children
        .into_iter()
        .find(|child| {
            let observed = wait(scene, child.get_geometry()).unwrap();
            (observed.x, observed.y, observed.width, observed.height)
                == (
                    f64::from(geometry.x),
                    f64::from(geometry.y),
                    f64::from(geometry.width),
                    f64::from(geometry.height),
                )
        })
        .expect("an input window at the rectangle");
    window
        .get_cursor()
        .unwrap()
        .and_then(|cursor| cursor.name().map(str::to_owned))
}

fn in_window(entry: &Entry, area: GdkRectangle) -> GdkRectangle {
    let origin = entry.widget().allocation();
    GdkRectangle {
        x: area.x + origin.x,
        y: area.y + origin.y,
        ..area
    }
}

#[test]
fn entry_text_and_plain_icons_show_the_text_cursor_as_update_cursors() {
    on_scenario_stack(|| {
        use EntryIconPosition::{Primary, Secondary};
        let entry = Entry::new("cursors").unwrap();
        entry.set_icon_from_pixbuf(Primary, Some(icon_pixels()));
        entry.set_icon_from_pixbuf(Secondary, Some(icon_pixels()));
        let scene = entry_scene(&entry);
        let text = || in_window(&entry, entry.get_text_area().unwrap());
        let icon = |position| in_window(&entry, entry.allocated_icon_area(position).unwrap());
        let text_cursor = Some("text".to_owned());
        assert_eq!(
            input_cursor(&scene, text()),
            text_cursor,
            "gtk_entry_realize"
        );
        assert_eq!(
            input_cursor(&scene, icon(Primary)),
            None,
            "activatable icon"
        );
        assert_eq!(input_cursor(&scene, icon(Secondary)), None);
        entry.set_icon_activatable(Secondary, false);
        assert_eq!(
            input_cursor(&scene, icon(Secondary)),
            text_cursor,
            "neither activatable nor a drag source"
        );
        let targets = SharedTargetList::new(&[]);
        targets.add_text_targets(0, None).unwrap();
        entry.set_icon_drag_source(
            Secondary,
            Some(&targets),
            GdkDragActions::new([GdkDragAction::Copy]),
        );
        entry.set_icon_sensitive(Secondary, false);
        assert_eq!(
            input_cursor(&scene, icon(Secondary)),
            text_cursor,
            "an insensitive icon"
        );
        entry.set_icon_sensitive(Secondary, true);
        assert_eq!(
            input_cursor(&scene, icon(Secondary)),
            None,
            "a drag source inherits the parent's cursor"
        );
        entry.widget().set_sensitive(false).unwrap();
        assert_eq!(input_cursor(&scene, text()), None, "an insensitive entry");
        assert_eq!(input_cursor(&scene, icon(Primary)), None);
        entry.widget().set_sensitive(true).unwrap();
        assert_eq!(input_cursor(&scene, text()), text_cursor);
        assert!(entry.take_interaction_error().is_none());
    });
}

#[test]
fn offscreen_widgets_are_drawable_while_visible_and_mapped_and_draw_nested() {
    on_scenario_stack(|| {
        let offscreen = OffscreenWindow::new().unwrap();
        bind_text_services(&offscreen.widget());
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let square = Label::new("");
        sized(&square.widget(), SQUARE, SQUARE);
        square
            .widget()
            .connect_draw(|draw| {
                let allocation = draw.widget.allocation();
                let rect = PixelRect::new(
                    i64::from(allocation.x),
                    i64::from(allocation.y),
                    allocation.width as u32,
                    allocation.height as u32,
                )
                .unwrap();
                draw.context.fill(rect, RED).unwrap();
                true
            })
            .unwrap();
        column.add(owned(&square)).unwrap();
        column.widget().show().unwrap();
        let widget = square.widget();
        assert!(!widget.is_drawable(), "unmapped");
        offscreen.set_child(Some(&owned(&column))).unwrap();
        offscreen.render().unwrap();
        assert!(widget.get_mapped() && widget.get_window().is_none());
        assert!(
            widget.is_drawable() && column.widget().is_drawable(),
            "gtk_widget_is_drawable: visible and mapped, no native window needed"
        );
        let pixbuf = offscreen.get_pixbuf().unwrap().expect("rendered");
        let center = SQUARE as u32 / CENTER_DIVISOR as u32;
        let allocation = widget.allocation();
        assert_eq!(
            pixbuf
                .surface()
                .pixel(allocation.x as u32 + center, allocation.y as u32 + center),
            Some(RED),
            "the box draws its drawable child into the raster"
        );
        widget.hide().unwrap();
        assert!(!widget.is_drawable(), "hidden");
        widget.show().unwrap();
        offscreen.widget().hide().unwrap();
        assert!(
            !widget.is_drawable() && widget.is_visible(),
            "unmapped with the window"
        );
        offscreen.widget().destroy();
    });
}

/// Presses a keysym by its keycode with an optional held modifier (xdotool would add Alt to
/// Xvfb's function keys when given their names).
fn press_keycode(modifier: Option<&str>, keysym: &str) {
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
    match modifier {
        Some(modifier) => xdotool(&["keydown", modifier, "key", &keycode, "keyup", modifier]),
        None => xdotool(&["key", &keycode]),
    }
}

fn tooltip_button(name: &str) -> Button {
    let button = Button::new(name);
    button.widget().set_can_focus(true).unwrap();
    button.widget().set_tooltip_text(Some(name)).unwrap();
    button.widget().show().unwrap();
    button
}

/// The tooltip popup's root position against the GTK placement below a widget: centered
/// under the anchor rectangle grown by the padding, its top at the rectangle's bottom.
fn assert_tooltip_below(scene: &Scene, widget: &WidgetState, popup: &GdkWindow) {
    let origin = wait(scene, scene.toplevel().get_window().unwrap().get_origin()).unwrap();
    let (x, y) = scene.point_in(widget, 0, 0);
    let allocation = widget.allocation();
    let geometry = wait(scene, popup.get_geometry()).unwrap();
    let placed = wait(scene, popup.get_origin()).unwrap();
    let anchor_x = origin.x as i32 + x - TOOLTIP_PADDING;
    let anchor_width = allocation.width + 2 * TOOLTIP_PADDING;
    let expected_x = anchor_x + anchor_width / CENTER_DIVISOR - geometry.width as i32 / 2;
    let expected_y = origin.y as i32 + y + allocation.height + TOOLTIP_PADDING;
    assert_eq!(
        (placed.x as i32, placed.y as i32),
        (expected_x, expected_y),
        "keyboard tooltips sit under the focus widget"
    );
}

#[test]
fn ctrl_f1_and_keyboard_focus_place_gtk_init_tooltips_at_the_focus_widget() {
    on_scenario_stack(|| {
        // The pointer rests outside the coming toplevel, so no crossing creates the tooltip.
        let away = [POINTER_AWAY.0.to_string(), POINTER_AWAY.1.to_string()];
        xdotool(&["mousemove", &away[0], &away[1]]);
        let fixed = Fixed::new();
        sized(&fixed.widget(), AREA_WIDTH, AREA_HEIGHT);
        let first = tooltip_button("first");
        let second = tooltip_button("second");
        fixed.put(&owned(&first), FIRST_AT.0, FIRST_AT.1).unwrap();
        fixed
            .put(&owned(&second), SECOND_AT.0, SECOND_AT.1)
            .unwrap();
        let scene = Scene::open(&owned(&fixed));
        scene.focus_native();
        first.widget().grab_focus().unwrap();
        let display = scene.toplevel().get_display().unwrap();
        let events = scene.events();
        assert!(
            events.display_tooltip_service(&display).is_none(),
            "no pointer motion yet: gtk_init's tooltip is created on demand"
        );
        press_keycode(Some("ctrl"), "F1");
        assert!(
            scene.settle_until(|| events
                .display_tooltip_service(&display)
                .is_some_and(|service| service.is_visible())),
            "Ctrl+F1 creates the display tooltip in keyboard mode and shows it: {:?}",
            first.widget().take_tooltip_error()
        );
        let service = events.display_tooltip_service(&display).unwrap();
        assert!(service.keyboard_mode_enabled());
        assert!(
            service
                .tooltip_widget()
                .is_some_and(|widget| same_widget(&widget, &first.widget()))
        );
        let popup = service.tooltip_window().widget();
        bind_text_services(&popup);
        assert!(scene.settle_until(|| popup.get_mapped()));
        assert_tooltip_below(&scene, &first.widget(), &popup.get_window().unwrap());
        scene.key("Tab");
        assert!(
            scene.settle_until(|| second.widget().has_focus()
                && service
                    .tooltip_widget()
                    .is_some_and(|widget| same_widget(&widget, &second.widget()))),
            "keyboard-mode focus moves the tooltip to the newly focused widget"
        );
        assert!(scene.settle_until(|| popup.get_mapped()));
        scene.settle_for(QUIET_PERIOD);
        assert_tooltip_below(&scene, &second.widget(), &popup.get_window().unwrap());
        // gtk_widget_trigger_tooltip_query (a motion synthesized where the pointer is, here over
        // the toplevel) requeries the keyboard widget in keyboard mode.
        scene.move_to(POINTER_REST);
        scene.settle_for(QUIET_PERIOD);
        let queries = NameLog::default();
        let sink = queries.clone();
        second
            .widget()
            .connect_query_tooltip(move |query| {
                sink.push(&format!("query:keyboard={}", query.keyboard));
                false
            })
            .unwrap();
        second.widget().set_tooltip_text(Some(CHANGED_TIP)).unwrap();
        second.widget().trigger_tooltip_query().unwrap();
        assert!(
            scene.settle_until(|| service.tooltip().label().text() == CHANGED_TIP),
            "the shown keyboard tooltip takes the new text: {:?}",
            queries.names()
        );
        assert!(
            queries
                .names()
                .iter()
                .all(|name| name == "query:keyboard=true")
        );
        assert!(
            service
                .tooltip_widget()
                .is_some_and(|widget| same_widget(&widget, &second.widget()))
        );
        press_keycode(Some("ctrl"), "F1");
        assert!(
            scene.settle_until(|| !service.keyboard_mode_enabled() && !service.is_visible()),
            "Ctrl+F1 again leaves keyboard mode and hides the tooltip"
        );
    });
}

fn action(name: &str) -> ActionEntry {
    ActionEntry {
        name: name.to_owned(),
        label: Some(name.to_owned()),
        tooltip: None,
        stock_id: None,
        accelerator: None,
        callback: None,
    }
}

#[test]
fn ui_manager_updates_on_the_default_loop_without_a_bound_loop() {
    on_scenario_stack(|| {
        let environment = ActionEnvironment::default();
        let manager = UiManager::new(&environment, &ToolEnvironment::default());
        let group = ActionGroup::new(&environment, "gap-ui");
        group
            .add_actions(
                &[action("FileMenu"), action("quit"), action("open")],
                ActionCallbackData::new(()),
            )
            .unwrap();
        manager.insert_action_group(&group, 0).unwrap();
        manager.add_ui_from_string(MENU_UI).unwrap();
        let bar = manager.get_widget("/MenuBar").unwrap().expect("menu bar");
        let scene = Scene::open(&bar);
        manager.add_ui_from_string(MORE_UI).unwrap();
        assert!(
            manager.updates_pending(),
            "the merge queues the idle update"
        );
        assert!(
            scene.settle_until(|| !manager.updates_pending()),
            "plain context iterations run the default-loop idle: {:?}",
            manager.take_error()
        );
        assert!(
            manager
                .get_widget("/MenuBar/FileMenu/open")
                .unwrap()
                .is_some()
        );
        assert!(manager.take_error().is_none());
    });
}

/// Poll period and bound of the deferred export's finishing timeout (5 s in all).
const PRINT_POLL_MS: u64 = 20;
const PRINT_POLL_LIMIT: u32 = 250;

fn scratch_file(name: &str) -> std::path::PathBuf {
    let directory = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("deep-gap-ui");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn print_run_without_a_loop_uses_the_parents_default_loop() {
    on_scenario_stack(|| {
        let scene = Scene::open(&owned(&Label::new("print parent")));
        let unparented = PrintOperation::new();
        unparented.set_n_pages(1).unwrap();
        unparented
            .set_export_filename(Some(
                scratch_file("none.pdf").to_string_lossy().into_owned(),
            ))
            .unwrap();
        assert!(matches!(
            unparented.run(PrintAction::Export, None, None),
            Err(PrintError::Unsupported("main loop"))
        ));

        let blocking = PrintOperation::new();
        blocking.set_n_pages(1).unwrap();
        blocking.set_allow_async(false).unwrap();
        blocking.set_show_progress(false).unwrap();
        let path = scratch_file("blocking.pdf");
        blocking
            .set_export_filename(Some(path.to_string_lossy().into_owned()))
            .unwrap();
        assert_eq!(
            blocking
                .run(PrintAction::Export, Some(&scene.window), None)
                .unwrap(),
            PrintResult::Apply,
            "a nested loop on the parent's context runs the operation"
        );
        assert!(std::fs::read(&path).unwrap().starts_with(b"%PDF"));

        let deferred = PrintOperation::new();
        deferred.set_n_pages(1).unwrap();
        deferred.set_allow_async(true).unwrap();
        deferred.set_show_progress(true).unwrap();
        deferred
            .set_export_filename(Some(
                scratch_file("deferred.pdf").to_string_lossy().into_owned(),
            ))
            .unwrap();
        deferred.connect_draw_page(|event| event.operation.set_defer_drawing().unwrap());
        let done = Rc::new(RefCell::new(None));
        let sink = done.clone();
        deferred.connect_done(move |event| *sink.borrow_mut() = Some(event.result));
        let environment = scene.runtime.window_environment();
        let shown = move || {
            environment
                .list_toplevels()
                .iter()
                .filter(|window| window.widget().is_visible())
                .count()
        };
        let before = shown();
        // GTK runs exports synchronously even with allow-async, so the deferred page is
        // finished from the parent's default loop once the progress dialog shows (bounded).
        let default_loop = scene.runtime.context().default_main_loop().unwrap();
        let (operation, appeared, polls) =
            (deferred.clone(), Rc::new(Cell::new(false)), Cell::new(0));
        let seen = appeared.clone();
        default_loop
            .timeout_add(PRINT_POLL_MS, move || {
                polls.set(polls.get() + 1);
                seen.set(shown() > before);
                if seen.get() || polls.get() >= PRINT_POLL_LIMIT {
                    operation.draw_page_finish().unwrap();
                    return false;
                }
                true
            })
            .unwrap();
        assert_eq!(
            deferred
                .run(PrintAction::Export, Some(&scene.window), None)
                .unwrap(),
            PrintResult::Apply,
            "an export runs to its end inside run, whatever allow-async says"
        );
        assert!(
            appeared.get(),
            "the progress dialog appears after its default-loop timeout"
        );
        assert_eq!(*done.borrow(), Some(PrintResult::Apply));
    });
}

#[test]
fn a_default_loop_recent_environment_coalesces_changes_on_plain_iterations() {
    on_scenario_stack(|| {
        let loose = MainContext::new();
        assert!(matches!(
            RecentEnvironment::for_default_loop(&loose, None, Some(scratch_file("loose.xbel"))),
            Err(RecentControlError::Storage(_))
        ));
        let scene = Scene::open(&owned(&Label::new("recent")));
        let context = scene.runtime.context();
        let environment = RecentEnvironment::for_default_loop(
            &context,
            None,
            Some(scratch_file("recently-used.xbel")),
        )
        .unwrap();
        let manager = context
            .wait_future(environment.get_default(), SETTLE_DEADLINE)
            .unwrap()
            .unwrap();
        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        manager.connect_changed(move |_| counter.set(counter.get() + 1));
        let data = RecentData {
            display_name: None,
            description: None,
            mime_type: RECENT_MIME.to_owned(),
            app_name: RECENT_APP.to_owned(),
            app_exec: RECENT_EXEC.to_owned(),
            groups: Vec::new(),
            is_private: false,
        };
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        manager.add_full(RECENT_URI, &data, now).unwrap();
        assert_eq!(changes.get(), 0, "changed is coalesced behind a timeout");
        assert!(
            scene.settle_until(|| changes.get() == 1),
            "the default-loop timeout emits changed: {:?}",
            manager.take_storage_error()
        );
        assert!(manager.has_item(RECENT_URI));
    });
}
