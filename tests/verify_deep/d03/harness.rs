//! Module: hex_toolkit.tests.verify_deep.d03.harness
//! Purpose: Share measurable leaf widgets, allocation traces and geometry helpers of the d03
//! layout batch.
//! Created: 2026-11-17
//! Architecture: Leaf is a custom WidgetClass whose minimum and natural sizes, request mode and
//! baseline are cells the test changes; it counts class measurements and records the for_size
//! each one received, so tests see the request cache and GTK's adjust_size_allocation of a
//! proposed size. allocations records "label:x,y wxh" from size-allocate into a NameLog.

use crate::fixture::NameLog;
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::widget::{WidgetClass, WidgetState};
use hex_toolkit::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetRequestMode,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The leaf's sizes and recorded class traffic; tests change sizes and then queue a resize.
pub struct LeafSpec {
    pub width: Cell<WidgetAxisSize>,
    pub height: Cell<WidgetAxisSize>,
    pub mode: Cell<WidgetRequestMode>,
    /// Height-for-width leaves keep width times height near this area (rounded up).
    pub area: Cell<i32>,
    /// A baseline above the bottom of the height request; None reports no baseline.
    pub baseline: Cell<Option<i32>>,
    pub width_calls: Cell<usize>,
    pub height_calls: Cell<usize>,
    /// Every for_size a contextual class measurement received, in call order.
    pub for_sizes: RefCell<Vec<i32>>,
    pub allocations: RefCell<Vec<(GdkRectangle, i32)>>,
}

impl LeafSpec {
    pub fn set_size(&self, width: i32, height: i32) {
        self.width.set(size(width, width));
        self.height.set(size(height, height));
    }
}

struct Leaf(Rc<LeafSpec>);

fn ceil_div(area: i32, extent: i32) -> i32 {
    (area + extent.max(1) - 1) / extent.max(1)
}

impl WidgetClass for Leaf {
    fn get_request_mode(&self, _widget: &WidgetState) -> WidgetRequestMode {
        self.0.mode.get()
    }

    fn get_preferred_width(&self, _widget: &WidgetState) -> WidgetAxisSize {
        self.0.width_calls.set(self.0.width_calls.get() + 1);
        self.0.width.get()
    }

    fn get_preferred_height(&self, _widget: &WidgetState) -> WidgetAxisSize {
        self.0.height_calls.set(self.0.height_calls.get() + 1);
        self.0.height.get()
    }

    fn get_preferred_height_for_width(&self, widget: &WidgetState, width: i32) -> WidgetAxisSize {
        self.0.for_sizes.borrow_mut().push(width);
        if self.0.mode.get() != WidgetRequestMode::HeightForWidth {
            return self.get_preferred_height(widget);
        }
        self.0.height_calls.set(self.0.height_calls.get() + 1);
        let height = ceil_div(self.0.area.get(), width);
        size(height, height)
    }

    fn get_preferred_width_for_height(&self, widget: &WidgetState, height: i32) -> WidgetAxisSize {
        self.0.for_sizes.borrow_mut().push(height);
        if self.0.mode.get() != WidgetRequestMode::WidthForHeight {
            return self.get_preferred_width(widget);
        }
        self.0.width_calls.set(self.0.width_calls.get() + 1);
        let width = ceil_div(self.0.area.get(), height);
        size(width, width)
    }

    fn has_baseline_support(&self, _widget: &WidgetState) -> bool {
        self.0.baseline.get().is_some()
    }

    fn get_preferred_height_and_baseline_for_width(
        &self,
        widget: &WidgetState,
        width: i32,
    ) -> (WidgetAxisSize, WidgetBaselines) {
        let height = if width < 0 {
            self.get_preferred_height(widget)
        } else {
            self.get_preferred_height_for_width(widget, width)
        };
        let baseline = self.0.baseline.get().unwrap_or(NO_WIDGET_BASELINE);
        (
            height,
            WidgetBaselines {
                minimum: baseline,
                natural: baseline,
            },
        )
    }

    fn size_allocate(
        &self,
        widget: &WidgetState,
        allocation: GdkRectangle,
        baseline: i32,
    ) -> Result<(), hex_toolkit::widget::WidgetClassError> {
        self.0.allocations.borrow_mut().push((allocation, baseline));
        widget.size_allocate_default(allocation)
    }
}

pub fn size(minimum: i32, natural: i32) -> WidgetAxisSize {
    WidgetAxisSize { minimum, natural }
}

pub fn rect(x: i32, y: i32, width: i32, height: i32) -> GdkRectangle {
    GdkRectangle {
        x,
        y,
        width,
        height,
    }
}

/// A shown constant-size leaf with equal minimum and natural sizes, named after its label.
pub fn leaf(name: &str, width: i32, height: i32) -> (WidgetState, Rc<LeafSpec>) {
    leaf_sized(name, size(width, width), size(height, height))
}

/// A shown constant-size leaf with distinct minimum and natural sizes.
pub fn leaf_sized(
    name: &str,
    width: WidgetAxisSize,
    height: WidgetAxisSize,
) -> (WidgetState, Rc<LeafSpec>) {
    let spec = Rc::new(LeafSpec {
        width: Cell::new(width),
        height: Cell::new(height),
        mode: Cell::new(WidgetRequestMode::ConstantSize),
        area: Cell::new(0),
        baseline: Cell::new(None),
        width_calls: Cell::new(0),
        height_calls: Cell::new(0),
        for_sizes: RefCell::new(Vec::new()),
        allocations: RefCell::new(Vec::new()),
    });
    let widget = WidgetState::with_class(Rc::new(Leaf(spec.clone())));
    widget.set_name(Some(name)).unwrap();
    widget.show().unwrap();
    (widget, spec)
}

/// A shown height-for-width leaf: width minimum/natural as given, height = ceil(area / width).
pub fn hfw_leaf(name: &str, width: WidgetAxisSize, area: i32) -> (WidgetState, Rc<LeafSpec>) {
    let (widget, spec) = leaf_sized(name, width, size(0, 0));
    spec.mode.set(WidgetRequestMode::HeightForWidth);
    spec.area.set(area);
    // The unconstrained height spans the natural width (minimum) to the minimum width.
    spec.height.set(size(
        ceil_div(area, width.natural),
        ceil_div(area, width.minimum),
    ));
    widget.queue_resize().unwrap();
    (widget, spec)
}

pub fn owned(widget: &WidgetState) -> OwnedWidget {
    OwnedWidget::new(widget.clone())
}

/// Records every size-allocate of the widget as "label:x,y wxh".
pub fn allocations(widget: &WidgetState, label: &str, log: &NameLog) {
    let (sink, label) = (log.clone(), label.to_owned());
    widget
        .connect_size_allocate(move |allocation| {
            sink.push(&format!("{label}:{}", show(allocation)))
        })
        .unwrap();
}

/// "x,y wxh" of a rectangle, the trace format of allocations.
pub fn show(rectangle: &GdkRectangle) -> String {
    format!(
        "{},{} {}x{}",
        rectangle.x, rectangle.y, rectangle.width, rectangle.height
    )
}

pub fn allocation_of(widget: &WidgetState) -> String {
    show(&widget.allocation())
}

pub fn width_of(widget: &WidgetState) -> (i32, i32) {
    let request = widget.get_preferred_width().unwrap();
    (request.minimum, request.natural)
}

pub fn height_of(widget: &WidgetState) -> (i32, i32) {
    let request = widget.get_preferred_height().unwrap();
    (request.minimum, request.natural)
}

pub fn horizontal() -> WidgetLayoutAxis {
    WidgetLayoutAxis::Horizontal
}

pub fn vertical() -> WidgetLayoutAxis {
    WidgetLayoutAxis::Vertical
}

/// Expected trace entries from literals.
pub fn entries(expected: &[&str]) -> Vec<String> {
    expected.iter().map(|entry| (*entry).to_owned()).collect()
}

/// Records every notify of a widget whose name is in the list.
pub fn notify_log(widget: &WidgetState, names: &[&'static str], log: &NameLog) {
    for name in names {
        let sink = log.clone();
        widget.connect_notify(Some(name), move |event| sink.push(event.name));
    }
}
