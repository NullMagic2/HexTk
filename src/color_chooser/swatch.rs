//! A single color sample. Palettes manage grouping, custom colors and the add action.
use super::*;

/// Shape shared by the swatches and add button in ColorPalette and ColorChooser.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SwatchShape {
    #[default]
    Round,
    /// A square with softened corners, matching Classic controls.
    Square,
}

struct SwatchState {
    color: GdkRgba,
    use_alpha: bool,
    selectable: bool,
    can_drop: bool,
}

#[doc(hidden)]
pub struct SwatchInner {
    face: crate::EventBox,
    shape: Cell<SwatchShape>,
    state: RefCell<SwatchState>,
    controller: RefCell<Option<EventController>>,
    activated: Signal<()>,
    selected: Signal<()>,
    color_changed: Signal<GdkRgba>,
}
impl Drop for SwatchInner {
    fn drop(&mut self) {
        if let Some(c) = self.controller.get_mut().take() {
            let _ = c.detach();
        }
    }
}

/// One independently selectable color. The default shape is round.
/// Click or press Space to select. Enter on a selected color activates it.
/// Use [ColorPalette] for grouped selection and the custom color action.
#[derive(Clone)]
pub struct ColorSwatch(Rc<SwatchInner>);
crate::impl_rc_handle!(ColorSwatch => SwatchInner);
pub(super) type WeakSwatch = crate::handle::WeakHandle<ColorSwatch>;
impl WidgetObject for ColorSwatch {
    fn widget_state(&self) -> WidgetState {
        self.0.face.widget()
    }
}

impl ColorSwatch {
    /// Create a round swatch at the standard chooser size.
    pub fn new(color: GdkRgba) -> Result<Self, ToolkitError> {
        Self::with_size(color, CHOOSER_SWATCH)
    }

    /// Set the side of the square hit area in logical pixels.
    pub fn with_size(color: GdkRgba, size: u32) -> Result<Self, ToolkitError> {
        Self::with_face(color, size, move |draw, sw, color| {
            palette::paint_chip(&draw.widget, &draw.context, sw.shape(), size, Some(color), sw.is_selected())
        })
    }

    pub(super) fn with_face(
        color: GdkRgba,
        size: u32,
        paint: impl Fn(&crate::widget::WidgetDraw, &Self, GdkRgba) -> Result<(), ToolkitError> + 'static,
    ) -> Result<Self, ToolkitError> {
        let color = clamped(color)?;
        let side = i32::try_from(size)
            .ok()
            .filter(|v| *v > 0)
            .ok_or_else(|| err_src("invalid swatch size"))?;
        let face = crate::EventBox::new();
        face.set_visible_window(false)?;
        face.widget().set_size_request(side, side);
        face
            .widget()
            .set_constructed_type("GtkColorSwatch", "colorswatch");
        face.widget().set_can_focus(true)?;
        face
            .widget()
            .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
        face
            .widget()
            .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        set_a11y_name(&face.widget(), &a11y_color_name(color))?;
        let s = Self(Rc::new(SwatchInner {
            face,
            shape: Cell::default(),
            state: RefCell::new(SwatchState {
                color,
                use_alpha: true,
                selectable: true,
                can_drop: false,
            }),
            controller: RefCell::new(None),
            activated: Signal::new(),
            selected: Signal::new(),
            color_changed: Signal::new(),
        }));
        let ctrl = EventController::with_class(&s.widget(), Rc::new(SwatchInput(s.downgrade())))
            .map_err(err_src)?;
        ctrl.set_propagation_phase(PropagationPhase::Target)
            .map_err(err_src)?;
        s.0.controller.replace(Some(ctrl));
        let weak = s.downgrade();
        s.widget().connect_draw(move |draw| {
            let Some(sw) = weak.upgrade() else {
                return false;
            };
            let mut color = sw.get_rgba();
            if !sw.use_alpha() {
                color.alpha = 1.;
            }
            paint(draw, &sw, color).is_ok()
        })?;
        let weak = s.downgrade();
        install_drag_source(
            &s.widget(),
            GDK_BUTTON1_MASK | GDK_BUTTON3_MASK,
            Rc::new(move || weak.upgrade().map(|s| s.get_rgba())),
        )?;
        let weak = s.downgrade();
        connect_drop(
            &s.widget(),
            Rc::new(move |c| {
                if let Some(sw) = weak.upgrade()
                    && sw.0.state.borrow().can_drop
                {
                    let _ = sw.set_rgba(c);
                }
            }),
        )?;
        s.widget().set_visible(true)?;
        Ok(s)
    }
    pub(super) fn downgrade(&self) -> WeakSwatch {
        crate::handle::RcHandle::downgrade(self)
    }
    pub fn widget(&self) -> WidgetState {
        self.0.face.widget()
    }
    // A group queues a single repaint once all of its outlines have changed.
    pub(super) fn set_group_shape(&self, shape: SwatchShape) {
        self.0.shape.set(shape);
    }
    pub fn shape(&self) -> SwatchShape {
        self.0.shape.get()
    }
    pub fn set_shape(&self, shape: SwatchShape) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.shape.replace(shape) != shape {
            self.widget().queue_draw()?;
        }
        Ok(())
    }
    pub fn get_rgba(&self) -> GdkRgba {
        self.0.state.borrow().color
    }
    pub fn set_rgba(&self, rgba: GdkRgba) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let rgba = clamped(rgba)?;
        let old = self.get_rgba();
        if old == rgba {
            return Ok(());
        }
        self.0.state.borrow_mut().color = rgba;
        set_a11y_name(&self.widget(), &a11y_color_name(rgba))?;
        if self.use_alpha() || rgb_of(old) != rgb_of(rgba) {
            self.widget().queue_draw()?;
        }
        self.0.color_changed.emit(&rgba);
        Ok(())
    }
    pub fn use_alpha(&self) -> bool {
        self.0.state.borrow().use_alpha
    }
    /// Show transparency over a checkerboard without changing the stored alpha.
    pub fn set_use_alpha(&self, v: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let old = std::mem::replace(&mut self.0.state.borrow_mut().use_alpha, v);
        if old != v && self.get_rgba().alpha < 1. {
            self.widget().queue_draw()?;
        }
        Ok(())
    }
    /// When disabled, a click activates the swatch without selecting it.
    pub fn set_selectable(&self, v: bool) {
        self.0.state.borrow_mut().selectable = v;
    }
    /// Accept colors dropped onto the sample. Off by default.
    pub fn set_can_drop(&self, v: bool) -> Result<(), ToolkitError> {
        if self.0.state.borrow().can_drop == v {
            return Ok(());
        }
        set_drop_site(&self.widget(), v)?;
        self.0.state.borrow_mut().can_drop = v;
        Ok(())
    }
    pub fn is_selected(&self) -> bool {
        self.widget()
            .get_state_flags()
            .contains(WidgetStateFlags::SELECTED)
    }
    pub fn set_selected(&self, sel: bool) -> Result<(), ToolkitError> {
        if self.is_selected() == sel {
            return Ok(());
        }
        if sel {
            self.widget()
                .set_state_flags(WidgetStateFlags::SELECTED, false)?;
        } else {
            self.widget()
                .unset_state_flags(WidgetStateFlags::SELECTED)?;
        }
        if sel {
            self.0.selected.emit(&());
        }
        Ok(())
    }
    crate::signal_methods! {
        pub connect connect_selected(&()) => [0.selected];
        pub connect connect_activated(&()) => [0.activated];
        pub connect connect_color_changed(&GdkRgba) => [0.color_changed];
    }
    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.selected.disconnect(id)
            || self.0.activated.disconnect(id)
            || self.0.color_changed.disconnect(id)
    }
    fn primary_action(&self) -> Result<bool, ToolkitError> {
        if self.0.state.borrow().selectable {
            self.set_selected(true)?;
        } else {
            self.0.activated.emit(&());
        }
        Ok(true)
    }

    fn key_press(&self, e: &GdkEvent) -> Result<bool, ToolkitError> {
        match key_name(e).as_deref() {
            Some("space" | "KP_Space") => self.primary_action(),
            Some("Return" | "ISO_Enter" | "KP_Enter") if self.is_selected() => {
                self.0.activated.emit(&());
                Ok(true)
            }
            Some("Return" | "ISO_Enter" | "KP_Enter") => self.primary_action(),
            _ => Ok(false),
        }
    }
    fn button_press(&self, e: &GdkEvent) -> Result<bool, ToolkitError> {
        if e.get_button() != Some(GDK_BUTTON_PRIMARY) {
            return Ok(false);
        }
        if e.get_event_type() == GdkEventType::DoubleButtonPress {
            if self.is_selected() {
                self.0.activated.emit(&());
            }
            return Ok(true);
        }
        self.widget().grab_focus()?;
        self.primary_action()
    }
}

struct SwatchInput(WeakSwatch);
impl EventControllerClass for SwatchInput {
    fn handle_event(&self, _: &EventController, e: &GdkEvent) -> Result<bool, ControllerError> {
        let Some(sw) = self.0.upgrade() else {
            return Ok(false);
        };
        let widget = sw.widget();
        if widget
            .get_state_flags()
            .contains(WidgetStateFlags::INSENSITIVE)
            && e.get_event_type() != GdkEventType::LeaveNotify
        {
            return Ok(false);
        }
        match e.get_event_type() {
            GdkEventType::EnterNotify => widget
                .set_state_flags(WidgetStateFlags::PRELIGHT, false)
                .map(|_| false),
            GdkEventType::LeaveNotify => widget
                .unset_state_flags(WidgetStateFlags::PRELIGHT)
                .map(|_| false),
            GdkEventType::KeyPress => sw.key_press(e),
            GdkEventType::ButtonPress | GdkEventType::DoubleButtonPress => sw.button_press(e),
            _ => Ok(false),
        }
        .map_err(err_ctrl)
    }
}
