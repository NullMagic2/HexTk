//! Module: hex_toolkit.tests.verify_hex.h07.support
//! Purpose: Share the layout batch's event log, measurable leaf widgets and Xvfb input scene.
//! Created: 2026-11-18
//! Architecture: Leaf is a custom WidgetClass with fixed minimum and natural sizes (or a
//! height-for-width area) that records every allocation it receives, so container tests assert
//! exact rectangles. Scene opens the xvfb-run display through gtk_init, shows one toplevel with
//! the caller's content and drives real XTEST pointer and wheel input through xdotool; input
//! arrives only by iterating the runtime context, and every wait is bounded.

use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::geometry::{GdkRectangle, PixelRect};
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget::{WidgetClass, WidgetClassError, WidgetState};
use hex_toolkit::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAxisSize, WidgetBaselines, WidgetRequestMode,
};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Upper bound of one settle loop or native round trip.
pub const SETTLE_DEADLINE: Duration = Duration::from_secs(5);
/// After the expected input, events that must not arrive get this long to show up.
pub const QUIET_PERIOD: Duration = Duration::from_millis(200);
const PUMP_STEP: Duration = Duration::from_millis(3);
const PROGRAM_NAME: &str = "verify_hex_h07";
/// Widget trees of toplevels can exceed the 2 MiB default test stack.
const SCENARIO_STACK_BYTES: usize = 8 * 1024 * 1024;
/// X core button numbers used by xdotool.
pub const PRIMARY_BUTTON: &str = "1";
pub const WHEEL_UP_BUTTON: &str = "4";
pub const WHEEL_DOWN_BUTTON: &str = "5";

/// Ordered callback names; clones share one log.
#[derive(Clone, Default)]
pub struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    pub fn push(&self, name: impl Into<String>) {
        self.0.borrow_mut().push(name.into());
    }

    pub fn names(&self) -> Vec<String> {
        self.0.borrow().clone()
    }

    /// The recorded names, then cleared.
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut())
    }

    pub fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

/// Runs a scenario on a thread with a larger stack and propagates its panic.
pub fn on_scenario_stack(scenario: impl FnOnce() + Send + 'static) {
    let handle = std::thread::Builder::new()
        .stack_size(SCENARIO_STACK_BYTES)
        .spawn(scenario)
        .expect("spawn scenario thread");
    if let Err(panic) = handle.join() {
        std::panic::resume_unwind(panic);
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

pub fn pixels(x: i64, y: i64, width: u32, height: u32) -> PixelRect {
    PixelRect::new(x, y, width, height).unwrap()
}

/// "x,y wxh" of a widget allocation.
pub fn placed(widget: &WidgetState) -> String {
    let allocation = widget.allocation();
    format!(
        "{},{} {}x{}",
        allocation.x, allocation.y, allocation.width, allocation.height
    )
}

/// "x,y wxh" of a pixel rectangle.
pub fn show(rectangle: PixelRect) -> String {
    format!(
        "{},{} {}x{}",
        rectangle.x(),
        rectangle.y(),
        rectangle.width(),
        rectangle.height()
    )
}

/// The sizes and allocations of one Leaf; tests change sizes and then queue a resize.
pub struct LeafSpec {
    pub width: Cell<WidgetAxisSize>,
    pub height: Cell<WidgetAxisSize>,
    pub mode: Cell<WidgetRequestMode>,
    /// Height-for-width leaves keep width times height at least this area.
    pub area: Cell<i32>,
    pub baseline: Cell<Option<i32>>,
    pub allocations: RefCell<Vec<(GdkRectangle, i32)>>,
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
        self.0.width.get()
    }

    fn get_preferred_height(&self, _widget: &WidgetState) -> WidgetAxisSize {
        self.0.height.get()
    }

    fn get_preferred_height_for_width(&self, widget: &WidgetState, width: i32) -> WidgetAxisSize {
        if self.0.mode.get() != WidgetRequestMode::HeightForWidth {
            return self.get_preferred_height(widget);
        }
        let height = ceil_div(self.0.area.get(), width);
        size(height, height)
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
    ) -> Result<(), WidgetClassError> {
        self.0.allocations.borrow_mut().push((allocation, baseline));
        widget.size_allocate_default(allocation)
    }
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
        allocations: RefCell::new(Vec::new()),
    });
    let widget = WidgetState::with_class(Rc::new(Leaf(spec.clone())));
    widget.set_name(Some(name)).unwrap();
    widget.show().unwrap();
    (widget, spec)
}

/// A shown constant-size leaf with equal minimum and natural sizes.
pub fn leaf(name: &str, width: i32, height: i32) -> WidgetState {
    leaf_sized(name, size(width, width), size(height, height)).0
}

pub fn owned(widget: &WidgetState) -> OwnedWidget {
    OwnedWidget::new(widget.clone())
}

pub fn width_of(widget: &WidgetState) -> (i32, i32) {
    let request = widget.get_preferred_width().unwrap();
    (request.minimum, request.natural)
}

/// Runs xdotool (XTEST) against the xvfb-run display and asserts it succeeded.
pub fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

/// A shown toplevel on Xvfb; dropping the scene destroys the toplevel.
pub struct Scene {
    pub runtime: ApplicationRuntime,
    _init: GtkInitialization,
    pub window: Window,
}

impl Scene {
    pub fn open(content: &OwnedWidget, width: i32, height: i32) -> Self {
        let runtime = ApplicationRuntime::default();
        let init = GtkInitialization::new(&runtime);
        let mut arguments = vec![PROGRAM_NAME.to_owned()];
        let opened = runtime
            .context()
            .wait_future(init.init_check(&mut arguments), SETTLE_DEADLINE)
            .expect("gtk_init_check finishes");
        assert!(opened, "Xvfb display must open");
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        window.set_default_size(width, height).unwrap();
        window.set_child(Some(content)).unwrap();
        let toplevel = window.widget();
        toplevel.show_all().unwrap();
        let scene = Self {
            runtime,
            _init: init,
            window,
        };
        let content = content.widget_state();
        assert!(
            scene.settle_until(|| toplevel.get_mapped()
                && content.get_mapped()
                && content.allocation().width > 1),
            "toplevel maps and allocates its content"
        );
        scene
    }

    pub fn toplevel(&self) -> WidgetState {
        self.window.widget()
    }

    /// Iterates the runtime context until the condition holds; false after the deadline.
    pub fn settle_until(&self, mut condition: impl FnMut() -> bool) -> bool {
        let context = self.runtime.context();
        let start = Instant::now();
        while start.elapsed() < SETTLE_DEADLINE {
            if condition() {
                return true;
            }
            let _ = context.iteration();
            std::thread::sleep(PUMP_STEP);
        }
        condition()
    }

    pub fn settle_for(&self, period: Duration) {
        let start = Instant::now();
        assert!(self.settle_until(|| start.elapsed() >= period));
    }

    /// Toplevel coordinates of a point given relative to a widget's allocation origin.
    pub fn point_in(&self, widget: &WidgetState, x: i32, y: i32) -> (i32, i32) {
        widget
            .translate_coordinates(&self.toplevel(), x, y)
            .unwrap()
            .expect("the widget shares the realized toplevel")
    }

    fn window_id(&self) -> String {
        let window = self.toplevel().get_window().expect("native toplevel");
        window.native_window().id().to_string()
    }

    /// Moves the XTEST pointer to toplevel coordinates.
    pub fn move_to(&self, point: (i32, i32)) {
        let (x, y) = (point.0.to_string(), point.1.to_string());
        xdotool(&["mousemove", "--window", &self.window_id(), &x, &y]);
    }

    /// One XTEST press and release of a button at toplevel coordinates.
    pub fn click_at(&self, point: (i32, i32), button: &str) {
        let (x, y) = (point.0.to_string(), point.1.to_string());
        xdotool(&[
            "mousemove",
            "--window",
            &self.window_id(),
            &x,
            &y,
            "mousedown",
            button,
            "mouseup",
            button,
        ]);
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        self.toplevel().destroy();
    }
}

/// The names of an owned widget's internal-inclusive children in class order.
pub fn all_children_names(object: &OwnedWidget) -> Vec<String> {
    object
        .all_children()
        .unwrap()
        .iter()
        .map(|child| child.widget_state().get_name().to_string())
        .collect()
}

/// Asserts a container refuses a child parented elsewhere, its own ancestor and a destroyed
/// child; add reports the debug text of its typed error. The container must be parentless.
pub fn assert_admission_refusals(
    container: &OwnedWidget,
    add: impl Fn(&OwnedWidget) -> Result<(), String>,
) {
    let elsewhere = hex_toolkit::widget_box::WidgetBox::new(
        hex_toolkit::box_layout::BoxOrientation::Horizontal,
        0,
    );
    let parented = leaf("parented", 1, 1);
    elsewhere.add(owned(&parented)).unwrap();
    let refused = add(&owned(&parented)).unwrap_err();
    assert!(refused.contains("AlreadyParented"), "{refused}");
    assert!(
        parented.container_parent().is_some(),
        "the refusal keeps the old parent"
    );
    let holder = hex_toolkit::widget_box::WidgetBox::new(
        hex_toolkit::box_layout::BoxOrientation::Vertical,
        0,
    );
    let holder_id = holder.add(container.clone()).unwrap();
    let refused = add(&OwnedWidget::new(holder.clone())).unwrap_err();
    assert!(refused.contains("ParentCycle"), "{refused}");
    holder.remove(holder_id).unwrap();
    let dead = leaf("dead", 1, 1);
    dead.destroy();
    let refused = add(&owned(&dead)).unwrap_err();
    assert!(refused.contains("Destroyed"), "{refused}");
    elsewhere.widget().destroy();
    holder.widget().destroy();
}
