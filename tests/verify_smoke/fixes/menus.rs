//! Module: hex_toolkit.tests.verify_smoke.fixes.menus
//! Purpose: Regression tests for the menus group: every menu item kind measures, allocates and
//! maps like GtkMenuItem (CSS box, child, toggle area, submenu arrow), alone and inside a Menu
//! and a MenuBar, and a popped-up menu on Xvfb activates a clicked item exactly once.
//! Created: 2026-11-17
//! Architecture: A pinned stylesheet on every item, menu and bar fixes the menuitem padding and
//! the check, radio, arrow and separator node extents, so requests are exact sums as in GTK 3.24.
//! Offscreen scenarios use the shared host; the popup scenario opens the xvfb-run display and
//! clicks through XTEST (xdotool) on the item's event window.

use crate::fixes::{Request, assert_allocated_inside};
use crate::fixture::{
    NATIVE_TIMEOUT, OffscreenHost, bind_text_services, on_scenario_stack, open_runtime_display,
};
use hex_toolkit::accelerator::{ACCEL_CONTROL, AcceleratorKey, AcceleratorLabel};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::gdk_window::GdkGravity;
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::image::Image;
use hex_toolkit::menu::{
    CheckMenuItem, ImageMenuItem, Menu, MenuBar, MenuEnvironment, MenuItem, RadioMenuItem,
    SeparatorMenuItem, TearoffMenuItem,
};
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::style_values::StyleValue;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{Button, Label, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{MainContext, Window};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Pinned menuitem padding and node extents of the stylesheet below.
const PAD_X: i32 = 3;
const PAD_Y: i32 = 2;
const INDICATOR_WIDTH: i32 = 12;
const ARROW_WIDTH: i32 = 8;
const SEPARATOR_REQUEST: (i32, i32) = (1, 7);
/// gtk_tearoff_menu_item: (border + 3) * 2 + horizontal padding wide, border * 2 + vertical
/// padding + top padding + 4 high while the menu is not torn off.
const TEAROFF_REQUEST: (i32, i32) = (3 * 2 + PAD_X * 2, PAD_Y * 2 + PAD_Y + 4);
const PINNED_CSS: &str = "menuitem { padding: 2px 3px; border-width: 0; margin: 0; \
     min-width: 0; min-height: 0; } \
     check, radio { min-width: 12px; min-height: 10px; padding: 0; border-width: 0; margin: 0; } \
     arrow { min-width: 8px; min-height: 6px; padding: 0; border-width: 0; margin: 0; } \
     separator { min-width: 1px; min-height: 1px; margin: 3px 0; padding: 0; border-width: 0; } \
     menu, menubar { padding: 0; border-width: 0; margin: 0; min-width: 0; min-height: 0; }";
/// GtkMenuItem toggle-spacing default, still read by GtkImageMenuItem.
const TOGGLE_SPACING: i32 = 5;
const IMAGE_SIDE: u32 = 24;
const IMAGE_COLOR: RgbaPixel = RgbaPixel {
    red: 0x20,
    green: 0x40,
    blue: 0x80,
    alpha: 0xff,
};
/// gtk_accel_label_get_accel_width adds this padding to a non-empty accelerator text.
const ACCEL_PADDING: i32 = 3;
const KEY_O: u32 = 0x6f;
const KEY_Q: u32 = 0x71;
const WINDOW_SIZE: (i32, i32) = (320, 200);
/// After the expected activation, a second one gets this long to show up.
const QUIET_PERIOD: Duration = Duration::from_millis(300);
/// GTK ignores a release this soon after the popup (menu shell release guard).
const RELEASE_GUARD: Duration = Duration::from_millis(600);
const PUMP_STEP: Duration = Duration::from_millis(5);
const CENTER_DIVISOR: i32 = 2;

fn pin_style(widget: &WidgetState) {
    let sheet = CssStylesheet::parse(PINNED_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
    widget
        .get_style_context()
        .unwrap()
        .add_provider(Arc::new(sheet));
}

/// Pins, shows and returns the item's widget.
fn prepared(item: &MenuItem) -> WidgetState {
    let widget = item.widget();
    pin_style(&widget);
    widget.show().unwrap();
    widget
}

fn child_of(item: &MenuItem) -> WidgetState {
    item.button()
        .get_child()
        .expect("menu item keeps its label child")
        .widget_state()
}

fn accel_label_of(item: &MenuItem) -> AcceleratorLabel {
    item.button()
        .get_child()
        .and_then(|child| child.downcast_ref::<AcceleratorLabel>().cloned())
        .expect("menu items caption with an accel label")
}

fn set_accel(item: &MenuItem, keyval: u32) {
    accel_label_of(item)
        .set_accel(AcceleratorKey {
            keyval,
            modifiers: ACCEL_CONTROL,
        })
        .unwrap();
}

/// The request of the label child plus the pinned menuitem padding.
fn boxed(child: Request) -> Request {
    let add = |size: hex_toolkit::widget_layout::WidgetAxisSize, extent: i32| {
        hex_toolkit::widget_layout::WidgetAxisSize {
            minimum: size.minimum + extent,
            natural: size.natural + extent,
        }
    };
    Request {
        width: add(child.width, PAD_X * 2),
        height: add(child.height, PAD_Y * 2),
    }
}

fn menu_with(environment: &MenuEnvironment, items: &[&MenuItem]) -> Menu {
    let menu = Menu::new(environment).unwrap();
    pin_style(&menu.widget());
    bind_text_services(&menu.widget());
    for item in items {
        prepared(item);
        menu.shell().append(item).unwrap();
    }
    menu
}

fn square_image() -> Image {
    let side = PixelDimensions::new(IMAGE_SIDE, IMAGE_SIDE).unwrap();
    Image::new_from_surface(
        CpuSurface::new(side, IMAGE_COLOR).unwrap(),
        RgbProfile::Srgb,
    )
}

/// Measures the menu and allocates it at its minimum width and height, as a popup does.
fn allocate_menu(menu: &Menu) -> GdkRectangle {
    let width = menu.measure(WidgetLayoutAxis::Horizontal, -1).unwrap();
    let height = menu
        .measure(WidgetLayoutAxis::Vertical, width.minimum)
        .unwrap();
    let rectangle = GdkRectangle {
        x: 0,
        y: 0,
        width: width.minimum,
        height: height.minimum,
    };
    menu.allocate(rectangle, -1).unwrap();
    rectangle
}

#[test]
fn every_item_kind_alone_requests_its_css_box_and_child() {
    on_scenario_stack(|| {
        let plain = MenuItem::new_with_label("Plain").unwrap();
        let check = CheckMenuItem::new_with_label("Plain").unwrap();
        let radio = RadioMenuItem::new_with_label(None, "Plain").unwrap();
        let image = ImageMenuItem::new_with_label("Plain").unwrap().item();
        let parent = MenuItem::new_with_label("Plain").unwrap();
        let submenu = Menu::new(&MenuEnvironment::default()).unwrap();
        parent.set_submenu(Some(&submenu)).unwrap();
        let separator = SeparatorMenuItem::new().unwrap();
        let tearoff = TearoffMenuItem::new().unwrap();
        let items: [&MenuItem; 7] = [
            &plain,
            check.item(),
            radio.item(),
            &image,
            &parent,
            &separator,
            &tearoff,
        ];
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        for item in items {
            prepared(item);
            column
                .pack_start(OwnedWidget::new(item.clone()), false, false, 0)
                .unwrap();
        }
        let owned = OwnedWidget::new(column);
        let host = OffscreenHost::new();
        host.map(&owned);
        for item in items {
            let widget = item.widget();
            assert!(widget.get_mapped(), "{item:?} maps in the host");
            let request = Request::of(&widget);
            assert!(request.is_non_zero(), "{item:?} requests {request:?}");
        }

        let label = Request::of(&child_of(&plain));
        assert!(label.is_non_zero(), "the label child measures: {label:?}");
        let expected = boxed(label);
        assert_eq!(Request::of(&plain.widget()), expected, "label plus padding");
        for item in [check.item(), radio.item(), &image] {
            assert_eq!(
                Request::of(&item.widget()),
                expected,
                "{item:?}: the toggle area is the menu's to add"
            );
        }
        assert_eq!(plain.toggle_size_request(0).unwrap(), 0);
        assert_eq!(image.toggle_size_request(0).unwrap(), 0, "no image");
        for item in [check.item(), radio.item()] {
            assert_eq!(
                item.toggle_size_request(0).unwrap(),
                INDICATOR_WIDTH,
                "{item:?}: the indicator node width, without toggle-spacing"
            );
        }
        let arrowed = Request::of(&parent.widget());
        assert_eq!(arrowed.width.minimum, expected.width.minimum + ARROW_WIDTH);
        assert_eq!(arrowed.width.natural, expected.width.natural + ARROW_WIDTH);
        assert_eq!(arrowed.height, expected.height, "the arrow is shorter");
        let separator_request = Request::of(&separator.widget());
        assert_eq!(
            (
                separator_request.width.minimum,
                separator_request.height.minimum
            ),
            SEPARATOR_REQUEST,
            "the separator node's min size and margins"
        );
        let tearoff_request = Request::of(&tearoff.widget());
        assert_eq!(
            (
                tearoff_request.width.minimum,
                tearoff_request.height.minimum
            ),
            TEAROFF_REQUEST
        );

        let child = child_of(&plain);
        assert_allocated_inside(&child, &plain.widget());
        assert_eq!(
            child.allocation().x,
            plain.widget().allocation().x + PAD_X,
            "no toggle area outside a menu"
        );
        assert!(matches!(
            plain.widget().style_get_property("horizontal-padding"),
            Ok(StyleValue::Number(value)) if value == 0.0
        ));
        assert!(plain.take_class_error().is_none());
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn menu_rows_share_the_toggle_column_and_align_accelerators() {
    on_scenario_stack(|| {
        let environment = MenuEnvironment::default();
        let open = MenuItem::new_with_label("Open").unwrap();
        let wrap = CheckMenuItem::new_with_label("Wrap lines").unwrap();
        let one = RadioMenuItem::new_with_label(None, "One").unwrap();
        let separator = SeparatorMenuItem::new().unwrap();
        let more = MenuItem::new_with_label("More").unwrap();
        more.set_submenu(Some(&Menu::new(&environment).unwrap()))
            .unwrap();
        let quit = MenuItem::new_with_label("Quit").unwrap();
        set_accel(&open, KEY_O);
        set_accel(&quit, KEY_Q);
        let menu = menu_with(
            &environment,
            &[&open, wrap.item(), one.item(), &separator, &more, &quit],
        );
        let items = [&open, wrap.item(), one.item(), &separator, &more, &quit];
        let labelled = [&open, wrap.item(), one.item(), &more, &quit];

        let width = menu.measure(WidgetLayoutAxis::Horizontal, -1).unwrap();
        let accel = [&open, &quit]
            .map(|item| accel_label_of(item).get_accel_width() as i32)
            .into_iter()
            .max()
            .unwrap();
        assert!(accel > ACCEL_PADDING, "accelerators are measured: {accel}");
        let widest = items
            .iter()
            .map(|item| Request::of(&item.widget()).width.minimum)
            .max()
            .unwrap();
        assert_eq!(
            width.minimum,
            widest + 2 * INDICATOR_WIDTH + accel,
            "gtk_menu_get_preferred_width: widest row, two toggle columns, accel column"
        );
        let caption = accel_label_of(&open).label();
        assert_eq!(
            Request::of(&child_of(&open)).width,
            Request::of(&caption.widget()).width,
            "an accel label requests its caption only"
        );
        let rows: i32 = items
            .iter()
            .map(|item| {
                let height = Request::of(&item.widget()).height.minimum;
                height.max(item.toggle_size_request(0).unwrap())
            })
            .sum();
        let height = menu
            .measure(WidgetLayoutAxis::Vertical, width.minimum)
            .unwrap();
        assert_eq!(height.minimum, rows, "rows stack without spacing");

        let rectangle = allocate_menu(&menu);
        for item in items {
            let allocation = item.widget().allocation();
            assert_eq!(
                (allocation.x, allocation.width),
                (rectangle.x, rectangle.width),
                "{item:?} spans the menu"
            );
        }
        let content_x = rectangle.x + PAD_X + INDICATOR_WIDTH;
        for item in labelled {
            assert_eq!(
                child_of(item).allocation().x,
                content_x,
                "{item:?}: labels line up after the shared toggle column"
            );
        }
        let plain_width = child_of(&open).allocation().width;
        assert_eq!(
            child_of(&more).allocation().width,
            plain_width - ARROW_WIDTH,
            "the submenu arrow takes the trailing edge"
        );
        let accel_column = rectangle.x + rectangle.width - PAD_X;
        for item in [&open, &quit] {
            let accelerator = accel_label_of(item)
                .accelerator_label()
                .widget()
                .allocation();
            let reserved = accel_label_of(item).get_accel_width() as i32;
            assert_eq!(
                accelerator.x,
                accel_column - reserved,
                "{item:?}: GTK draws the accelerator at width minus accel width"
            );
            assert_eq!(
                accelerator.x + accelerator.width,
                accel_column - ACCEL_PADDING,
                "{item:?}: accelerators end at one column edge"
            );
        }
        for item in items {
            assert!(item.take_class_error().is_none(), "{item:?}");
        }
        menu.widget().destroy();
    });
}

#[test]
fn reserve_toggle_size_controls_the_empty_toggle_column() {
    on_scenario_stack(|| {
        let environment = MenuEnvironment::default();
        let plain = MenuItem::new_with_label("Plain").unwrap();
        let menu = menu_with(&environment, &[&plain]);
        assert!(menu.get_reserve_toggle_size(), "GTK reserves by default");
        let probe = CheckMenuItem::new().unwrap();
        let reserved = probe.item().toggle_size_request(0).unwrap();
        probe.item().widget().destroy();
        assert!(reserved > 0, "a fresh check item has an indicator");
        let item_width = Request::of(&plain.widget()).width.minimum;
        let width = |menu: &Menu| {
            menu.measure(WidgetLayoutAxis::Horizontal, -1)
                .unwrap()
                .minimum
        };
        assert_eq!(
            width(&menu),
            item_width + 2 * reserved,
            "an unparented check item's indicator width is reserved"
        );
        let rectangle = allocate_menu(&menu);
        assert_eq!(
            child_of(&plain).allocation().x,
            rectangle.x + PAD_X + reserved
        );
        menu.set_reserve_toggle_size(false).unwrap();
        assert_eq!(width(&menu), item_width, "nothing reserved without toggles");
        let rectangle = allocate_menu(&menu);
        assert_eq!(child_of(&plain).allocation().x, rectangle.x + PAD_X);

        let check = CheckMenuItem::new_with_label("Plain").unwrap();
        prepared(check.item());
        menu.shell().append(check.item()).unwrap();
        assert_eq!(
            width(&menu),
            item_width + 2 * INDICATOR_WIDTH,
            "a check item still claims its indicator column"
        );
        let rectangle = allocate_menu(&menu);
        for item in [&plain, check.item()] {
            assert_eq!(
                child_of(item).allocation().x,
                rectangle.x + PAD_X + INDICATOR_WIDTH,
                "{item:?}"
            );
        }
        menu.widget().destroy();
    });
}

#[test]
fn image_items_reserve_their_image_in_the_toggle_column() {
    on_scenario_stack(|| {
        let environment = MenuEnvironment::default();
        let image = ImageMenuItem::new_with_label("Picture").unwrap();
        image.set_image(Some(&square_image())).unwrap();
        image.set_always_show_image(true).unwrap();
        let row_item = image.item();
        let plain = MenuItem::new_with_label("Plain").unwrap();
        let menu = menu_with(&environment, &[&row_item, &plain]);
        let picture = image.get_image().expect("the image is kept");
        picture.widget().show().unwrap();
        let side = IMAGE_SIDE as i32;
        let toggle = side + TOGGLE_SPACING;
        assert_eq!(row_item.toggle_size_request(0).unwrap(), toggle);
        let request = Request::of(&row_item.widget());
        assert_eq!(
            request.height.minimum,
            boxed(Request::of(&child_of(&row_item)))
                .height
                .minimum
                .max(side),
            "the item covers its image across the pack axis"
        );
        let rectangle = allocate_menu(&menu);
        for item in [&row_item, &plain] {
            assert_eq!(
                child_of(item).allocation().x,
                rectangle.x + PAD_X + toggle,
                "{item:?}"
            );
        }
        let row = row_item.widget().allocation();
        let placed = picture.widget().allocation();
        assert_eq!(
            placed.x,
            row.x + PAD_X + (toggle - TOGGLE_SPACING - side) / 2,
            "gtk_image_menu_item_size_allocate centers the image in the toggle area"
        );
        assert_eq!(placed.y, row.y + (row.height - side) / 2);
        assert_eq!((placed.width, placed.height), (side, side));
        menu.widget().destroy();
    });
}

#[test]
fn menu_bar_items_pack_horizontally_inside_the_bar() {
    on_scenario_stack(|| {
        let environment = MenuEnvironment::default();
        let bar = MenuBar::new(&environment);
        pin_style(&bar.widget());
        let file = MenuItem::new_with_label("File").unwrap();
        file.set_submenu(Some(&Menu::new(&environment).unwrap()))
            .unwrap();
        let edit = MenuItem::new_with_label("Edit").unwrap();
        let view = CheckMenuItem::new_with_label("View").unwrap();
        let items = [&file, &edit, view.item()];
        for item in items {
            prepared(item);
            bar.shell().append(item).unwrap();
        }
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let title = Label::new("Above the bar");
        title.widget().show().unwrap();
        column
            .pack_start(OwnedWidget::new(title.clone()), false, false, 0)
            .unwrap();
        bar.widget().show().unwrap();
        column
            .pack_start(OwnedWidget::new(bar.clone()), false, false, 0)
            .unwrap();
        let owned = OwnedWidget::new(column);
        let host = OffscreenHost::new();
        host.map(&owned);

        let requests = items.map(|item| Request::of(&item.widget()));
        assert_eq!(
            requests[0],
            boxed(Request::of(&child_of(&file))),
            "no submenu arrow inside a menu bar"
        );
        let toggles = items.map(|item| item.toggle_size_request(0).unwrap());
        assert_eq!(toggles, [0, 0, INDICATOR_WIDTH]);
        let bar_request = Request::of(&bar.widget());
        let summed: i32 = (0..items.len())
            .map(|index| requests[index].width.minimum + toggles[index])
            .sum();
        assert_eq!(
            bar_request.width.minimum, summed,
            "items add up along the bar"
        );
        let tallest = requests.iter().map(|request| request.height.minimum).max();
        assert_eq!(Some(bar_request.height.minimum), tallest);

        let strip = bar.widget().allocation();
        assert!(strip.y > 0, "the bar sits below the title: {strip:?}");
        let mut x = strip.x;
        for (index, item) in items.iter().enumerate() {
            let widget = item.widget();
            assert!(widget.get_mapped(), "{item:?} maps in the bar");
            assert_allocated_inside(&widget, &bar.widget());
            let allocation = widget.allocation();
            assert_eq!((allocation.x, allocation.y), (x, strip.y), "{item:?}");
            assert_eq!(allocation.height, strip.height);
            assert!(allocation.width >= requests[index].width.minimum + toggles[index]);
            x += allocation.width;
        }
        let row = view.item().widget().allocation();
        assert_eq!(
            child_of(view.item()).allocation().x,
            row.x + PAD_X + INDICATOR_WIDTH,
            "the bar allocates each item its own toggle size"
        );
        assert!(bar.take_source_error().is_none());
        host.unmap_and_destroy(&owned);
    });
}

fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

fn settle_until(context: &MainContext, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + NATIVE_TIMEOUT;
    while Instant::now() < deadline {
        if condition() {
            return true;
        }
        let _ = context.iteration();
        std::thread::sleep(PUMP_STEP);
    }
    condition()
}

fn settle_for(context: &MainContext, period: Duration) {
    let start = Instant::now();
    assert!(settle_until(context, || start.elapsed() >= period));
}

fn activation_counter(item: &MenuItem) -> Rc<Cell<u32>> {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    item.connect_activate(move |_| sink.set(sink.get() + 1));
    count
}

#[test]
fn popped_up_menu_maps_allocated_items_and_activates_a_click_once() {
    on_scenario_stack(|| {
        let (runtime, _init) = open_runtime_display("verify_smoke_fix_menus");
        let context = runtime.context();
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        bind_text_services(&window.widget());
        window
            .set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
            .unwrap();
        let anchor = Button::new("Anchor");
        anchor.widget().show().unwrap();
        window
            .set_child(Some(&OwnedWidget::new(anchor.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(settle_until(&context, || window.widget().get_mapped()));

        let environment = MenuEnvironment::default();
        environment.set_window_environment(&runtime.window_environment());
        let first = MenuItem::new_with_label("First").unwrap();
        let toggle = CheckMenuItem::new_with_label("Toggle").unwrap();
        let last = MenuItem::new_with_label("Last").unwrap();
        let items = [&first, toggle.item(), &last];
        let menu = menu_with(&environment, &items);
        let toplevel = menu.toplevel().expect("a menu owns its popup toplevel");
        bind_text_services(&toplevel.widget());
        let counts = items.map(activation_counter);
        menu.popup_at_widget(
            &anchor.widget(),
            GdkGravity::SouthWest,
            GdkGravity::NorthWest,
        )
        .unwrap();
        assert!(
            settle_until(&context, || toplevel.widget().get_mapped()
                && items.iter().all(|item| item.widget().get_mapped())),
            "popup maps: {:?}",
            menu.shell().take_class_error()
        );
        let request = Request::of(&menu.widget());
        assert!(request.is_non_zero(), "menu requests {request:?}");
        let surface = menu.widget().allocation();
        assert!(surface.width >= request.width.minimum);
        assert!(surface.height >= request.height.minimum);
        let mut bottom = 0;
        for item in items {
            assert!(Request::of(&item.widget()).is_non_zero(), "{item:?}");
            assert_allocated_inside(&item.widget(), &menu.widget());
            let allocation = item.widget().allocation();
            assert_eq!(allocation.width, surface.width, "{item:?} spans the menu");
            assert!(allocation.y >= bottom, "{item:?} follows the row above");
            bottom = allocation.y + allocation.height;
            assert_allocated_inside(&child_of(item), &item.widget());
        }

        settle_for(&context, RELEASE_GUARD);
        let target = last.button().get_event_window().expect("item event window");
        assert!(settle_until(&context, || target
            .is_logically_viewable()
            .unwrap_or(false)));
        let row = last.widget().allocation();
        let id = target.native_window().id().to_string();
        let (x, y) = (
            (row.width / CENTER_DIVISOR).to_string(),
            (row.height / CENTER_DIVISOR).to_string(),
        );
        xdotool(&[
            "mousemove",
            "--window",
            &id,
            &x,
            &y,
            "mousedown",
            "1",
            "mouseup",
            "1",
        ]);
        assert!(
            settle_until(&context, || counts[2].get() > 0),
            "the click activates the item: {:?}",
            menu.shell().take_class_error()
        );
        settle_for(&context, QUIET_PERIOD);
        assert_eq!(
            counts.map(|count| count.get()),
            [0, 0, 1],
            "exactly one activation, on the clicked item"
        );
        assert!(
            settle_until(&context, || !toplevel.widget().get_mapped()),
            "activating a leaf item pops the menu down"
        );
        menu.widget().destroy();
        window.widget().destroy();
    });
}
