//! Module: hex_toolkit.tests.verify_smoke.fixes.coords
//! Purpose: Regression tests for the coords group: translate_coordinates includes the scrolled
//! child windows of Viewport, Layout, TextView (text/border) and TreeView (header/bin), offscreen
//! and on Xvfb; TextView and TreeView coordinate conversions; unrealized widgets give nothing.
//! Created: 2026-11-17
//! Architecture: One scene (a Box with a scrolled Viewport, a Layout, a TextView with border
//! windows and a scrolled TreeView) is shown in the shared offscreen host or in an Xvfb toplevel
//! with the fixture text services. Expected points follow GTK 3.24's formulas from public
//! geometry; under Xvfb they are compared with X server window positions and XTEST clicks.

use crate::fixes::{press_counter, xdotool};
use crate::fixture::{
    NATIVE_TIMEOUT, bind_text_services, on_scenario_stack, open_runtime_display, presented_active,
};
use hex_toolkit::Window;
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::cell_renderer::{CellRenderer, CellRendererText};
use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
use hex_toolkit::fixed::{FixedChildId, LayoutCanvas};
use hex_toolkit::gdk_window::GdkWindow;
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::text_view::{TextView, TextViewWindowType};
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::tree_path::TreePath;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::tree_view_column::{TreeColumnSizing, TreeViewColumn};
use hex_toolkit::viewport::Viewport;
use hex_toolkit::widget::{Button, Label, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::window::OffscreenWindow;
use std::time::{Duration, Instant};

const SCENE_SPACING: i16 = 4;
const WINDOW_SIZE: (i32, i32) = (960, 420);
/// Halves an extent to find a widget's center.
const CENTER_DIVISOR: i32 = 2;
const PUMP_STEP: Duration = Duration::from_millis(5);
/// Mapping every row widget of a TreeView takes seconds on a debug build under Xvfb.
const TREE_MAP_TIMEOUT: Duration = Duration::from_secs(30);
/// After the expected click, presses that must not arrive get this long to show up.
const QUIET_PERIOD: Duration = Duration::from_millis(300);
/// Viewport in a ScrolledWindow: a view smaller than its content, a spacer above the Button.
const VIEW_SIZE: (i32, i32) = (200, 100);
const SPACER_SIZE: (i32, i32) = (800, 300);
const VIEW_SCROLL: (f64, f64) = (100.0, 150.0);
/// gdk_window_move takes integers: a fractional value moves the bin window by its truncation.
const FRACTIONAL_SCROLL: (f64, f64) = (37.75, 12.5);
/// Layout: a canvas larger than its view, the Button placed far from the origin, then moved.
const LAYOUT_VIEW: (i32, i32) = (200, 120);
const LAYOUT_EXTENT: (u32, u32) = (1000, 600);
const LAYOUT_PLACE: (i32, i32) = (250, 300);
const LAYOUT_MOVED: (i32, i32) = (320, 410);
const LAYOUT_SCROLL: (f64, f64) = (200.0, 260.0);
/// TextView: left and top border windows around the text window, a child in the text window,
/// one in each border window and one in the widget window; enough lines to scroll.
const TEXT_VIEW_SIZE: (i32, i32) = (260, 160);
const TEXT_BORDER_LEFT: i32 = 40;
const TEXT_BORDER_TOP: i32 = 24;
const TEXT_CHILD_PLACE: (i32, i32) = (30, 90);
const LEFT_CHILD_PLACE: (i32, i32) = (2, 5);
const TOP_CHILD_PLACE: (i32, i32) = (6, 3);
const WIDGET_CHILD_PLACE: (i32, i32) = (150, 120);
const TEXT_LINES: usize = 80;
const TEXT_SCROLL: f64 = 60.0;
/// TreeView in a ScrolledWindow: three fixed columns wider than the view, rows taller than it.
const TREE_SIZE: (i32, i32) = (150, 110);
const TREE_ROWS: usize = 12;
const TREE_COLUMN_WIDTH: i32 = 90;
const TREE_COLUMNS: usize = 3;
const TREE_SCROLL: (f64, f64) = (50.0, 40.0);
const EDITED_ROW: i32 = 3;
const PROBES: [(i64, i64); 3] = [(0, 0), (17, 23), (-5, 64)];

fn shown(object: impl WidgetObject + 'static) -> OwnedWidget {
    let owned = OwnedWidget::new(object);
    owned.widget_state().show().unwrap();
    owned
}

fn shown_button(caption: &str) -> Button {
    let button = Button::new(caption);
    button.widget().show_all().unwrap();
    button
}

fn sized_label(text: &str, size: (i32, i32)) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().set_size_request(size.0, size.1).unwrap();
    shown(label)
}

fn translate(source: &WidgetState, destination: &WidgetState) -> Option<(i32, i32)> {
    source.translate_coordinates(destination, 0, 0).unwrap()
}

/// gdk_window_move of a bin window to the negated adjustment values (truncated toward zero).
fn bin_shift(value: f64) -> i32 {
    -(value as i32)
}

/// The ScrolledWindow-held Viewport with a spacer above a Button.
struct ViewportPart {
    scrolled: ScrolledWindow,
    viewport: Viewport,
    button: WidgetState,
}

impl ViewportPart {
    fn new() -> Self {
        let scrolled = ScrolledWindow::new().unwrap();
        scrolled
            .widget()
            .set_size_request(VIEW_SIZE.0, VIEW_SIZE.1)
            .unwrap();
        let viewport = Viewport::new(None, None);
        let content = WidgetBox::new(BoxOrientation::Vertical, 0);
        content.widget().show().unwrap();
        content.add(sized_label("spacer", SPACER_SIZE)).unwrap();
        let button = shown_button("deep");
        content.add(OwnedWidget::new(button.clone())).unwrap();
        viewport.set_child(Some(shown(content))).unwrap();
        scrolled.set_child(Some(shown(viewport.clone()))).unwrap();
        scrolled.widget().show().unwrap();
        Self {
            scrolled,
            viewport,
            button: button.widget().clone(),
        }
    }

    fn scroll(&self, values: (f64, f64)) {
        self.viewport.hadjustment().set_value(values.0).unwrap();
        self.viewport.vadjustment().set_value(values.1).unwrap();
        let reached = (
            self.viewport.hadjustment().get_value(),
            self.viewport.vadjustment().get_value(),
        );
        assert_eq!(reached, values, "the scroll is not clamped");
    }

    /// GTK: the Button's allocation in the bin window, which sits at the negated values inside
    /// the view window at the content clip of the Viewport.
    fn expected(&self) -> (i32, i32) {
        let geometry = self.viewport.allocation().expect("allocated viewport");
        let outer = self.viewport.widget().allocation();
        let button = self.button.allocation();
        let values = (
            self.viewport.hadjustment().get_value(),
            self.viewport.vadjustment().get_value(),
        );
        (
            geometry.clip.x() as i32 - outer.x + bin_shift(values.0) + button.x,
            geometry.clip.y() as i32 - outer.y + bin_shift(values.1) + button.y,
        )
    }

    fn assert_translation(&self) {
        let viewport = self.viewport.widget();
        let expected = self.expected();
        assert_eq!(translate(&self.button, &viewport), Some(expected));
        assert_eq!(
            viewport
                .translate_coordinates(&self.button, expected.0, expected.1)
                .unwrap(),
            Some((0, 0)),
            "the inverse translation"
        );
    }
}

/// A Layout with one placed Button.
struct LayoutPart {
    layout: LayoutCanvas,
    button: WidgetState,
    child: FixedChildId,
    place: std::cell::Cell<(i32, i32)>,
}

impl LayoutPart {
    fn new() -> Self {
        let layout = LayoutCanvas::new(None, None).unwrap();
        layout
            .widget()
            .set_size_request(LAYOUT_VIEW.0, LAYOUT_VIEW.1)
            .unwrap();
        layout.set_size(LAYOUT_EXTENT.0, LAYOUT_EXTENT.1).unwrap();
        let button = shown_button("placed");
        let child = layout
            .put(
                &OwnedWidget::new(button.clone()),
                LAYOUT_PLACE.0,
                LAYOUT_PLACE.1,
            )
            .unwrap();
        layout.widget().show().unwrap();
        Self {
            layout,
            button: button.widget().clone(),
            child,
            place: std::cell::Cell::new(LAYOUT_PLACE),
        }
    }

    fn scroll(&self, values: (f64, f64)) {
        self.layout.get_hadjustment().set_value(values.0).unwrap();
        self.layout.get_vadjustment().set_value(values.1).unwrap();
        assert!(self.layout.take_scroll_error().is_none(), "the bin moves");
        let reached = (
            self.layout.get_hadjustment().get_value(),
            self.layout.get_vadjustment().get_value(),
        );
        assert_eq!(reached, values, "the scroll is not clamped");
    }

    fn move_to(&self, place: (i32, i32)) {
        self.layout
            .move_child(self.child, place.0, place.1)
            .unwrap();
        self.place.set(place);
    }

    /// GTK: the child is allocated at its place in the bin window, at the negated values.
    fn expected(&self) -> (i32, i32) {
        let place = self.place.get();
        (
            place.0 + bin_shift(self.layout.get_hadjustment().get_value()),
            place.1 + bin_shift(self.layout.get_vadjustment().get_value()),
        )
    }

    fn assert_translation(&self) {
        assert_eq!(
            translate(&self.button, &self.layout.widget()),
            Some(self.expected())
        );
    }
}

/// A ScrolledWindow-held TextView with left and top border windows and a child in the text,
/// left, top and widget windows, holding enough lines to scroll vertically.
struct TextPart {
    scrolled: ScrolledWindow,
    view: TextView,
    children: Vec<(TextViewWindowType, (i32, i32), WidgetState)>,
}

impl TextPart {
    fn new() -> Self {
        let view = TextView::new().unwrap();
        let scrolled = ScrolledWindow::new().unwrap();
        scrolled
            .widget()
            .set_size_request(TEXT_VIEW_SIZE.0, TEXT_VIEW_SIZE.1)
            .unwrap();
        let text: Vec<String> = (0..TEXT_LINES).map(|line| format!("line {line}")).collect();
        view.get_buffer().set_text(&text.join("\n")).unwrap();
        view.set_border_window_size(TextViewWindowType::Left, TEXT_BORDER_LEFT)
            .unwrap();
        view.set_border_window_size(TextViewWindowType::Top, TEXT_BORDER_TOP)
            .unwrap();
        let mut children = Vec::new();
        for (window, place, caption) in [
            (TextViewWindowType::Text, TEXT_CHILD_PLACE, "text"),
            (TextViewWindowType::Left, LEFT_CHILD_PLACE, "L"),
            (TextViewWindowType::Top, TOP_CHILD_PLACE, "T"),
            (TextViewWindowType::Widget, WIDGET_CHILD_PLACE, "W"),
        ] {
            let button = shown_button(caption);
            view.add_child_in_window(OwnedWidget::new(button.clone()), window, place.0, place.1)
                .unwrap();
            children.push((window, place, button.widget().clone()));
        }
        scrolled.set_child(Some(shown(view.clone()))).unwrap();
        scrolled.widget().show().unwrap();
        Self {
            scrolled,
            view,
            children,
        }
    }

    fn text_child(&self) -> WidgetState {
        self.children[0].2.clone()
    }

    fn offsets(&self) -> (i32, i32) {
        (
            self.view.get_hadjustment().get_value() as i32,
            self.view.get_vadjustment().get_value() as i32,
        )
    }

    /// GTK size_allocate: text/left/right children follow the vertical offset, text/top/bottom
    /// the horizontal one, in windows at the border sizes (text at left/top, left at top...).
    fn expected(&self, window: TextViewWindowType, place: (i32, i32)) -> (i32, i32) {
        let (xoffset, yoffset) = self.offsets();
        match window {
            TextViewWindowType::Text => (
                TEXT_BORDER_LEFT + place.0 - xoffset,
                TEXT_BORDER_TOP + place.1 - yoffset,
            ),
            TextViewWindowType::Left => (place.0, TEXT_BORDER_TOP + place.1 - yoffset),
            TextViewWindowType::Top => (TEXT_BORDER_LEFT + place.0 - xoffset, place.1),
            _ => place,
        }
    }

    fn assert_translation(&self) {
        let view = self.view.widget();
        for (window, place, child) in &self.children {
            assert_eq!(
                translate(child, &view),
                Some(self.expected(*window, *place)),
                "child of the {window:?} window"
            );
        }
        // A text-window child is placed in buffer coordinates.
        let to_view = translate(&self.text_child(), &view).unwrap();
        assert_eq!(
            self.view
                .buffer_to_window_coords(
                    TextViewWindowType::Widget,
                    TEXT_CHILD_PLACE.0,
                    TEXT_CHILD_PLACE.1
                )
                .unwrap(),
            to_view
        );
        assert_eq!(
            self.view
                .window_to_buffer_coords(TextViewWindowType::Widget, to_view.0, to_view.1)
                .unwrap(),
            TEXT_CHILD_PLACE
        );
    }
}

/// A TreeView in a ScrolledWindow with fixed columns wider than the view and more rows than fit.
struct TreePart {
    scrolled: ScrolledWindow,
    view: TreeView,
    columns: Vec<TreeViewColumn>,
    _store: ColumnListStore,
}

impl TreePart {
    fn new() -> Self {
        let store = ColumnListStore::new(&[ColumnType::String]).unwrap();
        for row in 0..TREE_ROWS {
            store
                .insert_with_values(-1, &[(0, ColumnValue::String(Some(format!("row {row}"))))])
                .unwrap();
        }
        let view = TreeView::new_with_model(store.model()).unwrap();
        let renderer = CellRendererText::new();
        renderer.set_editable(true).unwrap();
        let columns: Vec<_> = (0..TREE_COLUMNS)
            .map(|index| {
                let renderer: CellRenderer = renderer.renderer();
                let column = TreeViewColumn::new_with_attributes(
                    &format!("C{index}"),
                    &renderer,
                    &[("text", 0)],
                )
                .unwrap();
                column.set_sizing(TreeColumnSizing::Fixed).unwrap();
                column.set_fixed_width(TREE_COLUMN_WIDTH).unwrap();
                view.append_column(&column).unwrap();
                column
            })
            .collect();
        let scrolled = ScrolledWindow::new().unwrap();
        scrolled
            .widget()
            .set_size_request(TREE_SIZE.0, TREE_SIZE.1)
            .unwrap();
        scrolled.set_child(Some(shown(view.clone()))).unwrap();
        scrolled.widget().show().unwrap();
        Self {
            scrolled,
            view,
            columns,
            _store: store,
        }
    }

    fn scroll(&self, values: (f64, f64)) {
        self.view.get_hadjustment().set_value(values.0).unwrap();
        self.view.get_vadjustment().set_value(values.1).unwrap();
        let reached = (
            self.view.get_hadjustment().get_value(),
            self.view.get_vadjustment().get_value(),
        );
        assert_eq!(reached, values, "the scroll is not clamped");
    }

    /// gtk_tree_view_get_effective_header_height: the tallest header button while shown.
    fn header(&self) -> i64 {
        if !self.view.get_headers_visible() {
            return 0;
        }
        self.columns
            .iter()
            .map(|column| {
                let (minimum, _) = column.get_button().widget().get_preferred_size().unwrap();
                i64::from(minimum.height)
            })
            .max()
            .unwrap()
    }

    /// GTK's convert functions: bin x is tree x and lies at the negated horizontal value in
    /// the widget; bin y is below the header and shifted by the vertical scroll (dy).
    fn assert_conversions(&self) {
        let view = &self.view;
        let dx = i64::from(self.view.get_hadjustment().get_value() as i32);
        let dy = i64::from(self.view.get_vadjustment().get_value() as i32);
        let header = self.header();
        for (x, y) in PROBES {
            assert_eq!(
                view.convert_widget_to_bin_window_coords(x, y).unwrap(),
                (x + dx, y - header)
            );
            assert_eq!(
                view.convert_bin_window_to_widget_coords(x, y).unwrap(),
                (x - dx, y + header)
            );
            assert_eq!(
                view.convert_tree_to_bin_window_coords(x, y).unwrap(),
                (x, y - dy)
            );
            assert_eq!(
                view.convert_bin_window_to_tree_coords(x, y).unwrap(),
                (x, y + dy)
            );
            assert_eq!(
                view.convert_tree_to_widget_coords(x, y).unwrap(),
                (x - dx, y - dy + header)
            );
            assert_eq!(
                view.convert_widget_to_tree_coords(x, y).unwrap(),
                (x + dx, y + dy - header)
            );
            let tree = view.convert_widget_to_tree_coords(x, y).unwrap();
            assert_eq!(
                view.convert_tree_to_widget_coords(tree.0, tree.1).unwrap(),
                (x, y)
            );
        }
        let visible = view.get_visible_rect().unwrap();
        let allocation = view.widget().allocation();
        assert_eq!((visible.x, visible.y), (dx as i32, dy as i32));
        assert_eq!(
            (visible.width, visible.height),
            (allocation.width, allocation.height - header as i32)
        );
    }

    /// Header buttons are allocated at their column offset in the header window, which sits at
    /// the negated horizontal value at the top of the view.
    fn assert_translation(&self) {
        let view = self.view.widget();
        assert_eq!(
            (view.allocation().x, view.allocation().y),
            (0, 0),
            "the view fills its ScrolledWindow window"
        );
        let shift = bin_shift(self.view.get_hadjustment().get_value());
        for column in &self.columns {
            let button = column.get_button().widget().clone();
            assert_eq!(
                translate(&button, &view),
                Some((column.get_x_offset() + shift, 0)),
                "header button of column at {}",
                column.get_x_offset()
            );
        }
    }
}

/// The whole scene in one horizontal source Box.
struct Scene {
    source: WidgetBox,
    viewport: ViewportPart,
    layout: LayoutPart,
    text: TextPart,
    tree: TreePart,
}

impl Scene {
    fn new() -> Self {
        let source = WidgetBox::new(BoxOrientation::Horizontal, SCENE_SPACING);
        source.widget().show().unwrap();
        let scene = Self {
            source,
            viewport: ViewportPart::new(),
            layout: LayoutPart::new(),
            text: TextPart::new(),
            tree: TreePart::new(),
        };
        // Parts keep their requested heights, so each one can scroll vertically.
        for part in [
            scene.viewport.scrolled.widget(),
            scene.layout.layout.widget(),
            scene.text.scrolled.widget(),
            scene.tree.scrolled.widget(),
        ] {
            part.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Start)
                .unwrap();
        }
        scene
            .source
            .add(OwnedWidget::new(scene.viewport.scrolled.clone()))
            .unwrap();
        scene
            .source
            .add(OwnedWidget::new(scene.layout.layout.clone()))
            .unwrap();
        scene
            .source
            .add(OwnedWidget::new(scene.text.scrolled.clone()))
            .unwrap();
        scene
            .source
            .add(OwnedWidget::new(scene.tree.scrolled.clone()))
            .unwrap();
        scene
    }

    /// The deepest children of every part, for realization checks.
    fn children(&self) -> Vec<WidgetState> {
        let mut children = vec![self.viewport.button.clone(), self.layout.button.clone()];
        children.extend(self.text.children.iter().map(|(_, _, child)| child.clone()));
        children.extend(
            self.tree
                .columns
                .iter()
                .map(|column| column.get_button().widget().clone()),
        );
        children
    }

    fn assert_translations(&self, root: &WidgetState) {
        self.viewport.assert_translation();
        self.layout.assert_translation();
        self.text.assert_translation();
        self.tree.assert_translation();
        self.tree.assert_conversions();
        // Through the common toplevel: the part's own offset composes with the child's.
        for child in self.children() {
            let direct = translate(&child, root).expect("realized child");
            let mut parent = child.clone();
            while let Some(next) = parent.container_parent() {
                parent = next;
                if parent.get_has_window() || parent.container_parent().is_none() {
                    break;
                }
            }
            let to_parent = translate(&child, &parent).unwrap();
            let parent_to_root = translate(&parent, root).unwrap();
            assert_eq!(
                direct,
                (
                    to_parent.0 + parent_to_root.0,
                    to_parent.1 + parent_to_root.1
                ),
                "composition through a windowed parent"
            );
        }
    }

    fn scroll(&self) {
        self.viewport.scroll(VIEW_SCROLL);
        self.layout.scroll(LAYOUT_SCROLL);
        self.text
            .view
            .get_vadjustment()
            .set_value(TEXT_SCROLL)
            .unwrap();
        assert_eq!(self.text.view.get_vadjustment().get_value(), TEXT_SCROLL);
        self.tree.scroll(TREE_SCROLL);
    }
}

/// The scene in an offscreen raster host.
struct OffscreenScene {
    host: OffscreenWindow,
    scene: Scene,
}

impl OffscreenScene {
    fn open() -> Self {
        let host = OffscreenWindow::new().expect("offscreen window");
        bind_text_services(&host.widget());
        let scene = Scene::new();
        host.set_child(Some(&OwnedWidget::new(scene.source.clone())))
            .unwrap();
        Self { host, scene }
    }

    fn render(&self) {
        self.host.render().expect("host renders");
    }
}

impl Drop for OffscreenScene {
    fn drop(&mut self) {
        self.host.widget().destroy();
    }
}

/// The scene in a shown Xvfb toplevel.
struct NativeScene {
    runtime: ApplicationRuntime,
    _init: GtkInitialization,
    window: Window,
    scene: Scene,
}

impl NativeScene {
    fn open() -> Self {
        let (runtime, init) = open_runtime_display("verify_smoke_fix_coords");
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        bind_text_services(&window.widget());
        window
            .set_default_size(WINDOW_SIZE.0, WINDOW_SIZE.1)
            .unwrap();
        let scene = Scene::new();
        window
            .set_child(Some(&OwnedWidget::new(scene.source.clone())))
            .unwrap();
        Self {
            runtime,
            _init: init,
            window,
            scene,
        }
    }

    fn toplevel(&self) -> WidgetState {
        self.window.widget()
    }

    fn settle_until(&self, limit: Duration, mut condition: impl FnMut() -> bool) -> bool {
        let context = self.runtime.context();
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if condition() {
                return true;
            }
            let _ = context.iteration();
            std::thread::sleep(PUMP_STEP);
        }
        condition()
    }

    fn settle_for(&self, period: Duration) {
        let start = Instant::now();
        assert!(self.settle_until(period * 2, || start.elapsed() >= period));
    }

    /// Shows the toplevel and waits until every part is mapped and allocated.
    fn present(&self) {
        self.toplevel().show().unwrap();
        let scene = &self.scene;
        let (context, presented) = (self.runtime.context(), std::cell::Cell::new(false));
        assert!(
            self.settle_until(TREE_MAP_TIMEOUT, || {
                presented_active(&context, &self.window, &presented)
                    && scene.tree.view.widget().get_mapped()
                    && scene
                        .children()
                        .iter()
                        .all(|child| child.get_mapped() && child.allocation().width > 1)
            }),
            "the scene maps in the presented toplevel"
        );
    }

    fn position(&self, window: &GdkWindow) -> (i32, i32) {
        let position = self
            .runtime
            .context()
            .wait_future(window.get_position(), NATIVE_TIMEOUT)
            .expect("position query finishes")
            .expect("position of a live window");
        (position.0 as i32, position.1 as i32)
    }

    fn origin(&self, window: &GdkWindow) -> (i32, i32) {
        let origin = self
            .runtime
            .context()
            .wait_future(window.get_origin(), NATIVE_TIMEOUT)
            .expect("origin query finishes")
            .expect("origin of a live window");
        (origin.x as i32, origin.y as i32)
    }

    /// The X server places the bin windows where the translations put the children.
    fn assert_server_positions(&self) {
        let scene = &self.scene;
        let viewport = &scene.viewport.viewport;
        let bin = viewport.get_bin_window().expect("realized viewport bin");
        assert_eq!(
            self.position(&bin),
            (
                bin_shift(viewport.hadjustment().get_value()),
                bin_shift(viewport.vadjustment().get_value())
            )
        );
        let layout = &scene.layout.layout;
        let bin = layout.get_bin_window().expect("realized layout bin");
        assert_eq!(
            self.position(&bin),
            (
                bin_shift(layout.get_hadjustment().get_value()),
                bin_shift(layout.get_vadjustment().get_value())
            )
        );
        let tree = &scene.tree.view;
        let bin = tree.get_bin_window().expect("realized tree bin");
        let widget = tree.convert_bin_window_to_widget_coords(0, 0).unwrap();
        assert_eq!(self.position(&bin), (widget.0 as i32, widget.1 as i32));
        let text = &scene.text.view;
        let view_origin = self.origin(&text.widget().get_window().expect("text view window"));
        let text_origin = self.origin(
            &text
                .get_window(TextViewWindowType::Text)
                .expect("realized text window"),
        );
        assert_eq!(
            (text_origin.0 - view_origin.0, text_origin.1 - view_origin.1),
            (TEXT_BORDER_LEFT, TEXT_BORDER_TOP)
        );
    }

    fn center_of(&self, widget: &WidgetState) -> (i32, i32) {
        let allocation = widget.allocation();
        widget
            .translate_coordinates(
                &self.toplevel(),
                allocation.width / CENTER_DIVISOR,
                allocation.height / CENTER_DIVISOR,
            )
            .unwrap()
            .expect("the widget shares the realized toplevel")
    }

    fn click_at(&self, point: (i32, i32)) {
        let window = self.toplevel().get_window().expect("native toplevel");
        let id = window.native_window().id().to_string();
        let (x, y) = (point.0.to_string(), point.1.to_string());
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
    }

    /// A click at the translated center reaches the widget exactly once.
    fn assert_click_lands(&self, widget: &WidgetState) {
        let presses = press_counter(widget);
        self.click_at(self.center_of(widget));
        assert!(
            self.settle_until(NATIVE_TIMEOUT, || presses.get() >= 1),
            "the click lands"
        );
        self.settle_for(QUIET_PERIOD);
        assert_eq!(presses.get(), 1);
    }
}

impl Drop for NativeScene {
    fn drop(&mut self) {
        self.toplevel().destroy();
    }
}

/// Offscreen, translation follows the Viewport and Layout bins at 0, scrolled (fractions truncate
/// like gdk_window_move) and after a Layout move; rendering again after scrolling works.
#[test]
fn viewport_and_layout_translate_through_scroll_offsets_offscreen() {
    on_scenario_stack(|| {
        let fixture = OffscreenScene::open();
        fixture.render();
        let scene = &fixture.scene;
        let root = fixture.host.widget();
        let before = translate(&scene.viewport.button, &root).unwrap();
        scene.viewport.assert_translation();
        scene.layout.assert_translation();
        assert_eq!(
            translate(&scene.layout.button, &scene.layout.layout.widget()),
            Some(LAYOUT_PLACE)
        );

        scene.viewport.scroll(VIEW_SCROLL);
        scene.layout.scroll(LAYOUT_SCROLL);
        assert_eq!(
            translate(&scene.viewport.button, &root),
            Some((
                before.0 - VIEW_SCROLL.0 as i32,
                before.1 - VIEW_SCROLL.1 as i32
            )),
            "the scroll offset moves the point at once"
        );
        scene.viewport.assert_translation();
        scene.layout.assert_translation();
        fixture.render();
        scene.viewport.assert_translation();
        scene.layout.assert_translation();
        assert_eq!(
            translate(&scene.layout.button, &scene.layout.layout.widget()),
            Some((
                LAYOUT_PLACE.0 - LAYOUT_SCROLL.0 as i32,
                LAYOUT_PLACE.1 - LAYOUT_SCROLL.1 as i32
            ))
        );

        scene.viewport.scroll(FRACTIONAL_SCROLL);
        scene.layout.scroll(FRACTIONAL_SCROLL);
        scene.viewport.assert_translation();
        scene.layout.assert_translation();
        scene.layout.move_to(LAYOUT_MOVED);
        fixture.render();
        scene.layout.assert_translation();
        scene.viewport.scroll((0.0, 0.0));
        assert_eq!(translate(&scene.viewport.button, &root), Some(before));
    });
}

/// Offscreen, TextView text and border window children translate through their windows and
/// scroll offsets; buffer/window conversions follow GTK and agree with the text-window child.
#[test]
fn text_view_children_translate_through_their_windows_offscreen() {
    on_scenario_stack(|| {
        let fixture = OffscreenScene::open();
        fixture.render();
        let text = &fixture.scene.text;
        text.assert_translation();
        text.view.get_vadjustment().set_value(TEXT_SCROLL).unwrap();
        assert_eq!(text.view.get_vadjustment().get_value(), TEXT_SCROLL);
        fixture.render();
        text.assert_translation();
        let (xoffset, yoffset) = text.offsets();
        assert_eq!((xoffset, yoffset), (0, TEXT_SCROLL as i32));
        // GTK buffer_to_window_coords per window: the text window origin is the buffer offset,
        // border windows lie beside or above it.
        let area_width = text.view.widget().allocation().width - TEXT_BORDER_LEFT;
        let area_height = text.view.widget().allocation().height - TEXT_BORDER_TOP;
        let (bx, by) = TEXT_CHILD_PLACE;
        for (window, expected) in [
            (TextViewWindowType::Text, (bx - xoffset, by - yoffset)),
            (
                TextViewWindowType::Widget,
                (
                    bx - xoffset + TEXT_BORDER_LEFT,
                    by - yoffset + TEXT_BORDER_TOP,
                ),
            ),
            (
                TextViewWindowType::Left,
                (bx - xoffset + TEXT_BORDER_LEFT, by - yoffset),
            ),
            (
                TextViewWindowType::Top,
                (bx - xoffset, by - yoffset + TEXT_BORDER_TOP),
            ),
            (
                TextViewWindowType::Right,
                (bx - xoffset - area_width, by - yoffset),
            ),
            (
                TextViewWindowType::Bottom,
                (bx - xoffset, by - yoffset - area_height),
            ),
        ] {
            assert_eq!(
                text.view.buffer_to_window_coords(window, bx, by).unwrap(),
                expected,
                "{window:?}"
            );
            assert_eq!(
                text.view
                    .window_to_buffer_coords(window, expected.0, expected.1)
                    .unwrap(),
                (bx, by),
                "{window:?}"
            );
        }
        assert!(
            text.view
                .buffer_to_window_coords(TextViewWindowType::Private, bx, by)
                .is_err()
        );
    });
}

/// Offscreen, the TreeView convert functions follow the header and both scroll offsets (also
/// with hidden headers), and header buttons translate through the scrolled header window.
#[test]
fn tree_view_conversions_and_header_translation_follow_scrolling_offscreen() {
    on_scenario_stack(|| {
        let fixture = OffscreenScene::open();
        fixture.render();
        let tree = &fixture.scene.tree;
        assert!(tree.header() > 0, "visible headers have a height");
        tree.assert_conversions();
        tree.assert_translation();
        tree.scroll(TREE_SCROLL);
        tree.assert_conversions();
        tree.assert_translation();
        fixture.render();
        tree.assert_conversions();
        tree.assert_translation();
        tree.view.set_headers_visible(false).unwrap();
        fixture.render();
        assert_eq!(tree.header(), 0);
        tree.assert_conversions();
        tree.view.set_headers_visible(true).unwrap();
        fixture.render();
        tree.assert_conversions();
    });
}

/// Under Xvfb the same expectations hold at 0 and scrolled, the X server's bin and text window
/// positions agree, and clicks at the scrolled text and Layout children's centers land.
#[test]
fn every_part_translates_through_native_child_windows_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = NativeScene::open();
        fixture.present();
        let scene = &fixture.scene;
        let root = fixture.toplevel();
        scene.assert_translations(&root);
        fixture.assert_server_positions();

        scene.scroll();
        scene.assert_translations(&root);
        fixture.settle_for(QUIET_PERIOD);
        scene.assert_translations(&root);
        fixture.assert_server_positions();
        fixture.assert_click_lands(&scene.text.text_child());
        fixture.assert_click_lands(&scene.layout.button);
    });
}

/// The offscreen scene gives the same translations as the native one: at value 0 and scrolled.
#[test]
fn every_part_translates_through_raster_child_windows_offscreen() {
    on_scenario_stack(|| {
        let fixture = OffscreenScene::open();
        fixture.render();
        let root = fixture.host.widget();
        fixture.scene.assert_translations(&root);
        fixture.scene.scroll();
        fixture.scene.assert_translations(&root);
        fixture.render();
        fixture.scene.assert_translations(&root);
    });
}

/// gtk_widget_translate_coordinates returns FALSE while either widget is unrealized: before the
/// first render or presentation, and again after the offscreen host unrealizes.
#[test]
fn translate_coordinates_refuses_unrealized_scrolled_children() {
    on_scenario_stack(|| {
        let fixture = OffscreenScene::open();
        let root = fixture.host.widget();
        for child in fixture.scene.children() {
            assert!(!child.get_realized());
            assert_eq!(translate(&child, &root), None);
            assert_eq!(translate(&root, &child), None);
        }
        fixture.render();
        for child in fixture.scene.children() {
            assert!(
                translate(&child, &root).is_some(),
                "realized children translate"
            );
        }
        fixture.host.unrealize();
        for child in fixture.scene.children() {
            assert!(!child.get_realized());
            assert_eq!(translate(&child, &root), None);
        }

        let native = NativeScene::open();
        let root = native.toplevel();
        for child in native.scene.children() {
            assert_eq!(translate(&child, &root), None);
        }
        native.present();
        for child in native.scene.children() {
            assert!(
                translate(&child, &root).is_some(),
                "realized children translate"
            );
        }
    });
}

/// GTK puts the cell editable straight into the TreeView, in the bin window at the cell area
/// (bin coordinates), so it translates to convert_bin_window_to_widget_coords of that area.
#[test]
fn tree_view_editable_translates_through_the_bin_window() {
    on_scenario_stack(|| {
        let fixture = NativeScene::open();
        fixture.present();
        let tree = &fixture.scene.tree;
        tree.scroll(TREE_SCROLL);
        let path = TreePath::from_indices(&[EDITED_ROW]).unwrap();
        let column = &tree.columns[1];
        tree.view.set_cursor(&path, Some(column), true).unwrap();
        let editable = tree.view.get_edit_widget().expect("editing started");
        let editable = editable.widget();
        let parent = editable
            .container_parent()
            .expect("the editable has a parent");
        assert!(
            translate(&parent, &tree.view.widget()) == Some((0, 0)) && parent.get_has_window(),
            "the editable is a direct child of the view"
        );
        let area = tree.view.get_cell_area(Some(&path), Some(column)).unwrap();
        let widget = tree
            .view
            .convert_bin_window_to_widget_coords(i64::from(area.x), i64::from(area.y))
            .unwrap();
        assert_eq!(
            translate(&editable, &tree.view.widget()),
            Some((widget.0 as i32, widget.1 as i32))
        );
    });
}
