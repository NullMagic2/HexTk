//! Module: hex_toolkit.tests.verify_v09_entry.layout
//! Purpose: Verify toplevel size allocation of a shown Window on a real X display.
//! Created: 2026-11-13
//! Architecture: A per-test runtime opens Xvfb through GtkInitialization, gives the Window an
//! explicit font map and text services, and shows a vertical Box holding an Entry and a Label.
//! Frames, configures and input arrive only by iterating the runtime context; xwininfo reads the
//! X window size and xdotool clicks and types through XTEST.

use super::*;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::font::Font;
use hex_toolkit::font_chooser::{FontFace, FontMap};
use hex_toolkit::gdk_event::GdkEventType;
use hex_toolkit::gdk_window::GdkWindow;
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::text_attributes::TextFontDescription;
use hex_toolkit::text_run::TextShapingConfig;
use hex_toolkit::widget::{Label, LabelRenderServices, WeakWidgetState, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use std::rc::Rc;

/// A system face registered under the CSS initial family, so every default font resolves to it.
const FIXTURE_FONT_PATH: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
const FIXTURE_FONT_FAMILY: &str = "Sans";
const FIXTURE_FACE_NAME: &str = "Book";
const LATIN_SCRIPT: [u8; 4] = *b"Latn";
const COLUMN_SPACING: i16 = 4;
const SHORT_LABEL: &str = "label";
const ENTRY_NAME: &str = "v09-layout-entry";
/// Wider than the Entry's natural width in any Sans face.
const LONG_LABEL: &str = "a label much wider than the entry above it";
const DEFAULT_SIZE: (i32, i32) = (320, 200);
/// A default size set after the first map, which GTK no longer applies.
const LATE_DEFAULT_SIZE: (i32, i32) = (500, 300);

/// Explicit font services on the toplevel, inherited by every text widget below it.
pub(super) fn bind_text_services(window: &Window) {
    let bytes = std::fs::read(FIXTURE_FONT_PATH).expect("fixture font is readable");
    let font = Font::from_bytes(bytes.into()).expect("fixture font parses");
    let description = TextFontDescription {
        family: Some(FIXTURE_FONT_FAMILY.to_owned()),
        ..TextFontDescription::default()
    };
    let face = FontFace::new(std::sync::Arc::new(font), description, FIXTURE_FACE_NAME).unwrap();
    let widget = window.widget();
    widget
        .set_font_map(Some(&FontMap::new(vec![face])))
        .unwrap();
    let shaping = TextShapingConfig::new(LATIN_SCRIPT);
    widget
        .set_text_render_services(Some(Rc::new(LabelRenderServices::new(shaping))))
        .unwrap();
}

fn size_of(rectangle: GdkRectangle) -> (i32, i32) {
    (rectangle.width, rectangle.height)
}

/// True when inner lies inside outer and has a non-empty area.
fn contains(outer: GdkRectangle, inner: GdkRectangle) -> bool {
    inner.width > 1
        && inner.height > 1
        && inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.width <= outer.x + outer.width
        && inner.y + inner.height <= outer.y + outer.height
}

/// A shown toplevel holding a vertical Box with an Entry above a Label.
struct LayoutWindow {
    runtime: ApplicationRuntime,
    _init: GtkInitialization,
    window: Window,
    column: WidgetBox,
    entry: Entry,
    label: Label,
}

impl LayoutWindow {
    fn open(default_size: Option<(i32, i32)>) -> Self {
        let (runtime, init) = open_display();
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        bind_text_services(&window);
        let column = WidgetBox::new(BoxOrientation::Vertical, COLUMN_SPACING);
        let entry = Entry::new("").unwrap();
        let label = Label::new(SHORT_LABEL);
        column.add(OwnedWidget::new(entry.clone())).unwrap();
        column.add(OwnedWidget::new(label.clone())).unwrap();
        window
            .set_child(Some(&OwnedWidget::new(column.clone())))
            .unwrap();
        entry.widget().show().unwrap();
        label.widget().show().unwrap();
        column.widget().show().unwrap();
        if let Some((width, height)) = default_size {
            window.set_default_size(width, height).unwrap();
        }
        window.widget().show().unwrap();
        let fixture = Self {
            runtime,
            _init: init,
            window,
            column,
            entry,
            label,
        };
        assert!(
            fixture.settle_until(|| fixture.toplevel().get_mapped()),
            "toplevel maps"
        );
        fixture
    }

    fn toplevel(&self) -> WidgetState {
        self.window.widget()
    }

    fn settle_until(&self, condition: impl FnMut() -> bool) -> bool {
        settle_until(&self.runtime, condition)
    }

    fn native_id(&self) -> String {
        let native = self.toplevel().get_window().expect("native window");
        native.native_window().id().to_string()
    }

    /// The X window's size as the server reports it.
    fn native_size(&self) -> (i32, i32) {
        let output = std::process::Command::new("xwininfo")
            .args(["-id", &self.native_id()])
            .output()
            .expect("run xwininfo");
        assert!(output.status.success(), "xwininfo failed");
        let report = String::from_utf8_lossy(&output.stdout);
        let field = |name: &str| -> i32 {
            report
                .lines()
                .find_map(|line| line.trim().strip_prefix(name))
                .and_then(|value| value.trim().parse().ok())
                .unwrap_or_else(|| panic!("xwininfo reports {name}"))
        };
        (field("Width:"), field("Height:"))
    }

    fn natural_size(&self) -> (i32, i32) {
        let (_, natural) = self.toplevel().get_preferred_size().unwrap();
        (natural.width, natural.height)
    }

    /// Waits until both the allocation and the X window have the expected size.
    fn settle_to_size(&self, expected: impl Fn(&Self) -> (i32, i32)) -> bool {
        self.settle_until(|| {
            let size = expected(self);
            size_of(self.toplevel().allocation()) == size && self.native_size() == size
        })
    }

    /// Clicks button 1 through XTEST at the Entry's center once presentation has activated the
    /// toplevel; returns that point in toplevel window coordinates.
    fn click_entry_center(&self) -> (i32, i32) {
        let (context, presented) = (self.runtime.context(), std::cell::Cell::new(false));
        assert!(
            self.settle_until(|| presented_active(&context, &self.window, &presented)),
            "presentation activates the toplevel"
        );
        let entry = self.entry.widget();
        let allocation = entry.allocation();
        let (x, y) = entry
            .translate_coordinates(
                &self.toplevel(),
                allocation.width / 2,
                allocation.height / 2,
            )
            .unwrap()
            .expect("entry is inside the toplevel");
        let window = self.native_id();
        let (column, row) = (x.to_string(), y.to_string());
        xdotool(&[
            "mousemove",
            "--window",
            &window,
            &column,
            &row,
            "click",
            "1",
        ]);
        (x, y)
    }

    /// Children fill the toplevel: the Box covers it, the Entry spans its width above the Label.
    fn assert_children_fill(&self) {
        let bounds = self.toplevel().allocation();
        let column = self.column.widget().allocation();
        let entry = self.entry.widget().allocation();
        let label = self.label.widget().allocation();
        assert_eq!(column, bounds, "the Box fills the toplevel");
        assert!(contains(bounds, entry), "entry {entry:?} in {bounds:?}");
        assert!(contains(bounds, label), "label {label:?} in {bounds:?}");
        assert_eq!(entry.width, bounds.width, "the Entry fills the width");
        assert!(
            label.y >= entry.y + entry.height + i32::from(COLUMN_SPACING),
            "label {label:?} sits below entry {entry:?}"
        );
    }
}

impl Drop for LayoutWindow {
    fn drop(&mut self) {
        self.toplevel().destroy();
    }
}

#[test]
fn shown_toplevel_maps_at_its_natural_size_with_allocated_children() {
    on_scenario_stack(|| {
        let fixture = LayoutWindow::open(None);
        assert!(
            fixture.settle_to_size(LayoutWindow::natural_size),
            "allocation {:?}, X window {:?}, natural {:?}",
            fixture.toplevel().allocation(),
            fixture.native_size(),
            fixture.natural_size()
        );
        let bounds = fixture.toplevel().allocation();
        assert_eq!((bounds.x, bounds.y), (0, 0));
        let (width, height) = fixture.natural_size();
        assert!(width > 1 && height > 1, "natural size {width}x{height}");
        fixture.assert_children_fill();
    });
}

#[test]
fn default_size_set_before_show_sizes_the_native_window() {
    on_scenario_stack(|| {
        let fixture = LayoutWindow::open(Some(DEFAULT_SIZE));
        assert!(
            fixture.settle_to_size(|_| DEFAULT_SIZE),
            "allocation {:?}, X window {:?}",
            fixture.toplevel().allocation(),
            fixture.native_size()
        );
        fixture.assert_children_fill();
    });
}

#[test]
fn child_queue_resize_grows_the_mapped_toplevel_and_ignores_late_default_size() {
    on_scenario_stack(|| {
        let fixture = LayoutWindow::open(None);
        assert!(fixture.settle_to_size(LayoutWindow::natural_size));
        let (first_width, first_height) = fixture.natural_size();
        let entry_before = fixture.entry.widget().allocation();
        // Once mapped GTK no longer applies the default size; only the request can grow it.
        let (late_width, late_height) = LATE_DEFAULT_SIZE;
        fixture
            .window
            .set_default_size(late_width, late_height)
            .unwrap();
        fixture.label.set_text(LONG_LABEL).unwrap();
        let (grown_width, grown_height) = fixture.natural_size();
        assert!(grown_width > first_width, "{grown_width} > {first_width}");
        assert_eq!(grown_height, first_height);
        assert!(
            fixture.settle_to_size(|_| (grown_width, grown_height)),
            "allocation {:?}, X window {:?}",
            fixture.toplevel().allocation(),
            fixture.native_size()
        );
        fixture.assert_children_fill();
        let entry_after = fixture.entry.widget().allocation();
        assert_eq!(entry_after.width, grown_width);
        assert_eq!(
            (entry_after.y, entry_after.height),
            (entry_before.y, entry_before.height)
        );
        assert_eq!(fixture.label.widget().allocation().width, grown_width);
    });
}

/// As in GTK the press belongs to the Entry's text area window: the Entry is its target, with
/// coordinates relative to that window, and stops it before the toplevel.
#[test]
fn click_at_the_entry_position_lands_inside_its_text_area() {
    on_scenario_stack(|| {
        let fixture = LayoutWindow::open(None);
        assert!(fixture.settle_to_size(LayoutWindow::natural_size));
        let presses = Rc::new(std::cell::RefCell::new(Vec::new()));
        let record = presses.clone();
        let entry = fixture.entry.widget();
        let handler = entry
            .connect_event(move |event| {
                if event.event.get_event_type() == GdkEventType::ButtonPress {
                    let coords = event.event.get_coords().expect("press coordinates");
                    record.borrow_mut().push((coords, event.target));
                }
                false
            })
            .unwrap();
        let toplevel_presses = Rc::new(std::cell::Cell::new(0));
        let count = toplevel_presses.clone();
        let toplevel = fixture.toplevel();
        let toplevel_handler = toplevel
            .connect_event(move |event| {
                if event.event.get_event_type() == GdkEventType::ButtonPress {
                    count.set(count.get() + 1);
                }
                false
            })
            .unwrap();
        let (x, y) = fixture.click_entry_center();
        assert!(
            fixture.settle_until(|| !presses.borrow().is_empty()),
            "a press reaches the entry"
        );
        entry.disconnect_event(handler);
        toplevel.disconnect_event(toplevel_handler);
        let (press, target) = presses.borrow()[0];
        assert!(target, "the entry owns the event window");
        assert_eq!(toplevel_presses.get(), 0, "the entry stops the press");
        let allocation = entry.allocation();
        let text = fixture.entry.get_text_area().unwrap();
        let origin = (allocation.x + text.x, allocation.y + text.y);
        assert_eq!(
            (press.x + f64::from(origin.0), press.y + f64::from(origin.1)),
            (f64::from(x), f64::from(y))
        );
        assert!(
            0.0 <= press.x
                && press.x < f64::from(text.width)
                && 0.0 <= press.y
                && press.y < f64::from(text.height),
            "press {press:?} inside text area {text:?}"
        );
    });
}

#[test]
fn click_at_the_entry_focuses_it_and_typing_arrives() {
    on_scenario_stack(|| {
        let fixture = LayoutWindow::open(None);
        assert!(fixture.settle_to_size(LayoutWindow::natural_size));
        let native = fixture.toplevel().get_window().expect("native window");
        let context = fixture.runtime.context();
        block_on(Some(&context), native.focus(X11FocusTime::current_time())).unwrap();
        fixture.window.set_focus(None).unwrap();
        assert!(fixture.settle_until(|| !fixture.entry.widget().has_focus()));
        let (x, y) = fixture.click_entry_center();
        assert!(
            fixture.settle_until(|| fixture.entry.widget().has_focus()),
            "the click at ({x}, {y}) focuses the entry"
        );
        xdotool(&["type", "--delay", "20", "typed"]);
        assert!(
            fixture.settle_until(|| fixture.entry.get_text().unwrap() == "typed"),
            "text {:?}",
            fixture.entry.get_text()
        );
    });
}

/// The toplevel's input-only child window owned by the named widget, as GTK registers it.
fn owned_input_child(fixture: &LayoutWindow, name: &str) -> Option<GdkWindow> {
    let native = fixture.toplevel().get_window().expect("native window");
    let context = fixture.runtime.context();
    let children = block_on(Some(&context), native.get_children()).unwrap();
    children.into_iter().find(|child| {
        let owner = child
            .get_user_data()
            .and_then(|data| data.downcast::<WeakWidgetState>().ok())
            .and_then(|owner| owner.upgrade());
        owner.is_some_and(|owner| &*owner.get_name() == name)
    })
}

/// gtk_entry_realize's text area: an input-only child of the widget window over the text
/// allocation with the Entry as user data, moved by size_allocate and destroyed on unrealize.
#[test]
fn entry_text_area_window_follows_allocation_and_unrealize() {
    on_scenario_stack(|| {
        let fixture = LayoutWindow::open(None);
        fixture.entry.widget().set_name(Some(ENTRY_NAME)).unwrap();
        assert!(fixture.settle_to_size(LayoutWindow::natural_size));
        let context = fixture.runtime.context();
        let area = owned_input_child(&fixture, ENTRY_NAME).expect("entry text area window");
        assert!(block_on(Some(&context), area.is_input_only()).unwrap());
        assert!(
            fixture.settle_until(|| {
                fixture.entry.widget().get_mapped() && area.is_logically_viewable().unwrap()
            }),
            "map shows the text area"
        );
        let expected = |fixture: &LayoutWindow| {
            let allocation = fixture.entry.widget().allocation();
            let text = fixture.entry.get_text_area().unwrap();
            (
                f64::from(allocation.x + text.x),
                f64::from(allocation.y + text.y),
                f64::from(text.width),
                f64::from(text.height),
            )
        };
        let geometry = |area: &GdkWindow| {
            let geometry = block_on(Some(&context), area.get_geometry()).unwrap();
            (geometry.x, geometry.y, geometry.width, geometry.height)
        };
        assert_eq!(geometry(&area), expected(&fixture));
        let (narrow_width, _) = fixture.natural_size();
        fixture.label.set_text(LONG_LABEL).unwrap();
        assert!(fixture.settle_until(|| {
            size_of(fixture.toplevel().allocation()).0 > narrow_width
                && geometry(&area) == expected(&fixture)
        }));
        let toplevel = fixture.toplevel();
        toplevel.hide().unwrap();
        assert!(fixture.settle_until(|| !area.is_logically_viewable().unwrap_or(false)));
        block_on(Some(&context), toplevel.unrealize()).unwrap();
        assert!(!fixture.entry.widget().get_realized());
        assert!(area.is_destroyed(), "unrealize destroys the text area");
    });
}
