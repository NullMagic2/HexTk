//! Precision color editor shared by ColorChooser and ColorButton.
use super::*;
use crate::{
    entry::EntryIconPosition::Secondary,
    label_decoration::LabelRuleStyle,
    menu::{MenuEnvironment, SlidingController},
};
use std::f64::consts::TAU;
mod paint;

const SIDE: i32 = 304;
const CENTER: f64 = SIDE as f64 / 2.;
const DISC: f64 = 106.;
const RING: f64 = 128.;
use super::artwork::END;

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Hue,
    Disc,
    Alpha,
}

#[derive(Clone, Copy, PartialEq)]
struct Color {
    rgba: GdkRgba,
    hsv: HsvColor,
}

impl Color {
    fn from_rgba(rgba: GdkRgba) -> Result<Self, ToolkitError> {
        let rgba = clamped(rgba)?;
        Ok(Self { rgba, hsv: rgb_to_hsv(rgba)? })
    }
    fn set_hsv(&mut self, hsv: HsvColor) -> Result<(), ToolkitError> {
        let [red, green, blue] = hsv_to_rgb(hsv)?;
        self.rgba = GdkRgba { red, green, blue, ..self.rgba };
        self.hsv = hsv;
        Ok(())
    }
    fn channels(self, hsv: bool) -> [f64; 3] {
        if hsv {
            [
                (self.hsv.hue * 360.).round(),
                (self.hsv.saturation * 100.).round(),
                (self.hsv.value * 100.).round(),
            ]
        } else {
            rgb_of(self.rgba).map(|v| (v * 255.).round())
        }
    }
    // Elliptical square-to-disc mapping keeps all four corners reachable.
    fn cursor(self) -> (f64, f64) {
        let x = 2. * self.hsv.saturation - 1.;
        let y = 1. - 2. * self.hsv.value;
        (DISC * x * (1. - y * y / 2.).sqrt(), DISC * y * (1. - x * x / 2.).sqrt())
    }
}

fn saturation_value(x: f64, y: f64) -> (f64, f64) {
    let r = DISC.max((x * x + y * y).sqrt());
    let (x, y) = (x / r, y / r);
    let axis = |x: f64, y: f64| {
        let d = 2. + x * x - y * y;
        let k = 2. * std::f64::consts::SQRT_2 * x;
        0.5 * ((d + k).max(0.).sqrt() - (d - k).max(0.).sqrt())
    };
    ((0.5 + axis(x, y) * 0.5).clamp(0., 1.), (0.5 - axis(y, x) * 0.5).clamp(0., 1.))
}

#[doc(hidden)]
pub struct EditorInner {
    body: WidgetBox,
    wheel: crate::EventBox,
    opacity: WidgetBox,
    strip: crate::EventBox,
    original: ColorSwatch,
    sample: ColorSwatch,
    hex: Entry,
    percent: Entry,
    labels: [Label; 3],
    spins: [SpinButton; 3],
    hsv_mode: Cell<bool>,
    syncing: Cell<bool>,
    color: Cell<Color>,
    initial: Cell<Color>,
    drag: Cell<Option<(Part, Color)>>,
    changed: Signal<GdkRgba>,
    art: RefCell<paint::Art>,
}

/// Edit hue on the ring, saturation and value in the well, and opacity on paper.
/// The original sample restores the starting color, including its opacity.
#[derive(Clone)]
pub struct ColorEditor(Rc<EditorInner>);
crate::impl_rc_handle!(ColorEditor => EditorInner);
impl WidgetObject for ColorEditor {
    fn widget_state(&self) -> WidgetState {
        self.widget()
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.0.body.show_all_children()
    }
}

impl ColorEditor {
    pub fn new() -> Result<Self, ToolkitError> {
        use BoxOrientation::*;
        let color = Color::from_rgba(NEW_CUSTOM)?;
        let body = WidgetBox::new(Vertical, 0);
        body.widget().set_constructed_type("GtkColorEditor", "box");
        body.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
        let top = WidgetBox::new(Horizontal, 16);
        let wheel = artwork::control()?;
        wheel.widget().set_size_request(SIDE, SIDE);
        wheel.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        let controls = WidgetBox::new(Vertical, 6);
        controls.widget().set_size_request(184, -1);
        controls.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        let samples = WidgetBox::new(Horizontal, 8);
        samples.set_homogeneous(true)?;
        let original = paint::well(NEW_CUSTOM)?;
        let sample = paint::well(NEW_CUSTOM)?;
        original.widget().set_tooltip_text(Some("Restore original color"))?;
        sample.widget().set_can_focus(false)?;
        for (name, sw) in [("Original", &original), ("New", &sample)] {
            let col = WidgetBox::new(Vertical, 0);
            sw.set_selectable(false);
            let label = Label::new(name);
            label.set_mnemonic_widget(Some(&sw.widget()))?;
            col.pack_start(OwnedWidget::new(sw.clone()), false, true, 0)?;
            col.pack_start(OwnedWidget::new(label), false, true, 0)?;
            samples.pack_start(OwnedWidget::new(col), true, true, 0)?;
        }
        controls.add(OwnedWidget::new(samples))?;
        let hex = Entry::with_fixed_metrics("", |c| c)?;
        hex.set_width_chars(10);
        set_a11y_name(&hex.widget(), "Hex color")?;
        hex.set_icon_from_pixbuf(Secondary, Some(paint::copy_icon()?));
        hex.set_icon_activatable(Secondary, true);
        hex.set_icon_tooltip_text(Secondary, Some("Copy color"))?;
        controls.add(OwnedWidget::new(hex.clone()))?;
        let mode = SlidingController::new(&MenuEnvironment::default());
        mode.append("RGB")?;
        let hsv_id = mode.append("HSV")?.id();
        controls.add(OwnedWidget::new(mode.clone()))?;
        let labels = ["R", "G", "B"].map(Label::new);
        let spin = || SpinButton::with_range(0., 255., 1.);
        let spins = [spin()?, spin()?, spin()?];
        for (label, sp) in labels.iter().zip(&spins) {
            let row = WidgetBox::new(Horizontal, 8);
            label.widget().set_size_request(20, -1);
            label.set_mnemonic_widget(Some(&sp.widget()))?;
            row.pack_start(OwnedWidget::new(label.clone()), false, true, 0)?;
            row.pack_start(OwnedWidget::new(sp.clone()), true, true, 0)?;
            controls.add(OwnedWidget::new(row))?;
        }
        top.pack_start(OwnedWidget::new(wheel.clone()), false, true, 0)?;
        top.pack_start(OwnedWidget::new(controls), true, true, 0)?;
        body.add(OwnedWidget::new(top))?;
        let opacity = WidgetBox::new(Vertical, 6);
        opacity.widget().set_margin_top(22);
        opacity.widget().set_margin_bottom(16);
        opacity.widget().set_margin_start(6);
        let heading = SectionHeading::new("Opacity");
        heading.set_rule_style(LabelRuleStyle::Sunken);
        heading.widget().set_size_request(-1, 22);
        opacity.add(heading.into_owned_widget())?;
        let row = WidgetBox::new(Horizontal, 12);
        let strip = artwork::control()?;
        strip.widget().set_size_request(160, 52);
        strip.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        let percent = Entry::with_fixed_metrics("", |c| c)?;
        percent.set_width_chars(5);
        percent.set_alignment(0.5);
        percent.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        set_a11y_name(&percent.widget(), "Opacity percent")?;
        row.pack_start(OwnedWidget::new(strip.clone()), true, true, 0)?;
        row.pack_start(OwnedWidget::new(percent.clone()), false, true, 0)?;
        opacity.add(OwnedWidget::new(row))?;
        body.add(OwnedWidget::new(opacity.clone()))?;
        let ed = Self(Rc::new(EditorInner {
            body,
            wheel,
            opacity,
            strip,
            original,
            sample,
            hex,
            percent,
            labels,
            spins,
            hsv_mode: Cell::default(),
            syncing: Cell::default(),
            color: Cell::new(color),
            initial: Cell::new(color),
            drag: Cell::default(),
            changed: Signal::new(),
            art: RefCell::default(),
        }));
        let weak = ed.downgrade();
        mode.connect_changed(move |item| {
            if let Some(ed) = weak.upgrade() {
                let _ = ed.mode(item.id() == hsv_id);
            }
        });
        ed.connect_parts()?;
        ed.sync_fields()?;
        ed.widget().show_all()?;
        ed.0.opacity.widget().set_no_show_all(true)?;
        Ok(ed)
    }
    pub fn widget(&self) -> WidgetState {
        self.0.body.widget()
    }
    fn downgrade(&self) -> crate::handle::WeakHandle<Self> {
        crate::handle::RcHandle::downgrade(self)
    }
    pub fn dialog(&self, parent: Option<&Window>) -> Result<DialogWindow, ToolkitError> {
        self.0.initial.set(self.0.color.get());
        self.0.original.set_rgba(self.get_rgba())?;
        let d = fan::picker_dialog(parent, "Edit color", OwnedWidget::new(self.clone()), "_Select")?;
        let weak = self.downgrade();
        d.connect_response(move |(_, r)| {
            if let Some(ed) = weak.upgrade() {
                if *r == ResponseId::OK {
                    let _ = ed.apply_entries();
                } else {
                    let _ = ed.restore();
                }
            }
        });
        Ok(d)
    }
    pub fn get_rgba(&self) -> GdkRgba {
        let mut c = self.0.color.get().rgba;
        if !self.0.sample.use_alpha() {
            c.alpha = 1.;
        }
        c
    }
    pub fn set_rgba(&self, c: GdkRgba) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let mut color = Color::from_rgba(c)?;
        if color.hsv.saturation == 0. {
            color.hsv.hue = self.0.color.get().hsv.hue;
        }
        self.update(color)
    }
    pub(super) fn begin(&self, rgba: GdkRgba, hsv: HsvColor) -> Result<(), ToolkitError> {
        let color = Color { rgba, hsv };
        self.0.initial.set(color);
        self.0.original.set_rgba(rgba)?;
        self.update(color)?;
        self.sync_entries()
    }
    pub fn restore(&self) -> Result<(), ToolkitError> {
        self.update(self.0.initial.get())
    }
    pub fn set_use_alpha(&self, v: bool) -> Result<(), ToolkitError> {
        if self.0.sample.use_alpha() == v {
            return Ok(());
        }
        self.0.opacity.widget().set_visible(v)?;
        self.0.original.set_use_alpha(v)?;
        self.0.sample.set_use_alpha(v)?;
        self.sync_entries()
    }
    crate::signal_methods! {pub connect connect_changed(&GdkRgba) => [0.changed];}
    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.changed.disconnect(id)
    }

    fn connect_parts(&self) -> Result<(), ToolkitError> {
        let weak = self.downgrade();
        self.0.original.connect_activated(move |_| {
            if let Some(ed) = weak.upgrade() {
                let _ = ed.restore();
            }
        });
        let weak = self.downgrade();
        self.0.hex.connect_icon_button(move |e| {
            if e.pressed
                && let Some(ed) = weak.upgrade()
            {
                let _ = ed.commit(false);
                let _ = ed.0.hex.select_all().and_then(|_| ed.0.hex.copy_clipboard());
            }
        });
        for (alpha, entry) in [(false, &self.0.hex), (true, &self.0.percent)] {
            let weak = self.downgrade();
            entry.connect_activate(move |_| {
                if let Some(ed) = weak.upgrade() {
                    let _ = ed.commit(alpha);
                }
            });
            let weak = self.downgrade();
            entry.widget().connect_specific_event(WidgetEventKind::FocusOut, move |_| {
                if let Some(ed) = weak.upgrade() {
                    let _ = ed.commit(alpha);
                }
                false
            })?;
        }
        for (i, sp) in self.0.spins.iter().enumerate() {
            let weak = self.downgrade();
            sp.connect_value_changed(move |_| {
                if let Some(ed) = weak.upgrade()
                    && !ed.0.syncing.get()
                {
                    let _ = ed.spin_changed(i);
                }
            });
        }
        for (alpha, w, name) in [
            (false, self.0.wheel.widget(), "Hue, saturation and brightness"),
            (true, self.0.strip.widget(), "Opacity"),
        ] {
            w.set_can_focus(true)?;
            set_a11y_name(&w, name)?;
            let weak = self.downgrade();
            w.connect_draw(move |e| weak.upgrade().is_some_and(|ed| ed.paint(e, alpha).is_ok()))?;
            let weak = self.downgrade();
            w.connect_event(move |e| {
                weak.upgrade().is_some_and(|ed| ed.input(&e.event, alpha).unwrap_or(false))
            })?;
        }
        Ok(())
    }
    fn update(&self, next: Color) -> Result<(), ToolkitError> {
        let prev = self.0.color.replace(next);
        if prev == next {
            return Ok(());
        }
        self.invalidate(prev, next)?;
        self.0.sample.set_rgba(next.rgba)?;
        self.sync_fields()?;
        if prev.rgba != next.rgba {
            self.0.changed.emit(&self.get_rgba());
        }
        Ok(())
    }
    fn mode(&self, hsv: bool) -> Result<(), ToolkitError> {
        if self.0.hsv_mode.replace(hsv) == hsv {
            return Ok(());
        }
        self.sync_fields()
    }
    fn sync_fields(&self) -> Result<(), ToolkitError> {
        let hsv = self.0.hsv_mode.get();
        let names = if hsv { ["H", "S", "V"] } else { ["R", "G", "B"] };
        let upper = if hsv { [360., 100., 100.] } else { [255.; 3] };
        let channels = self.0.color.get().channels(hsv);
        self.0.syncing.set(true);
        let result = (|| {
            for (i, sp) in self.0.spins.iter().enumerate() {
                if sp.range().1 != upper[i] {
                    self.0.labels[i].set_text(names[i])?;
                    sp.set_range(0., upper[i])?;
                }
                if sp.value() != channels[i] {
                    sp.set_value(channels[i])?;
                }
            }
            self.sync_entries()
        })();
        self.0.syncing.set(false);
        result
    }
    fn spin_changed(&self, i: usize) -> Result<(), ToolkitError> {
        let v = self.0.spins[i].value();
        let mut c = self.0.color.get();
        if self.0.hsv_mode.get() {
            let mut h = c.hsv;
            match i {
                0 => h.hue = v / 360.,
                1 => h.saturation = v / 100.,
                _ => h.value = v / 100.,
            }
            c.set_hsv(h)?;
            self.update(c)
        } else {
            let mut rgba = c.rgba;
            match i {
                0 => rgba.red = v / 255.,
                1 => rgba.green = v / 255.,
                _ => rgba.blue = v / 255.,
            }
            self.set_rgba(rgba)
        }
    }
    fn hex(&self) -> String {
        let c = self.get_rgba();
        let mut text = hex_text(c);
        if c.alpha < 1. {
            text.push_str(&format!("{:02X}", scale_round(c.alpha, 255.)));
        }
        text
    }
    fn percent(&self) -> String {
        format!("{}%", scale_round(self.get_rgba().alpha, 100.))
    }
    fn sync_entries(&self) -> Result<(), ToolkitError> {
        self.0.hex.set_text(&self.hex())?;
        self.0.percent.set_text(&self.percent())
    }
    fn commit(&self, alpha: bool) -> Result<(), ToolkitError> {
        let mut c = self.0.color.get();
        if alpha {
            let text = self.0.percent.get_text()?;
            if text == self.percent() {
                return Ok(());
            }
            if let Ok(value) = text.trim().trim_end_matches('%').parse::<f64>()
                && value.is_finite()
            {
                c.rgba.alpha = value.clamp(0., 100.) / 100.;
                self.update(c)?;
            }
        } else {
            let text = self.0.hex.get_text()?;
            if text == self.hex() {
                return Ok(());
            }
            if let Some(rgba) = fan::parse(&text, c.rgba.alpha)
                .or_else(|| GdkRgba::parse(&text).ok().map(|v| GdkRgba { alpha: c.rgba.alpha, ..v }))
            {
                self.set_rgba(rgba)?;
            }
        }
        self.sync_entries()
    }
    pub(super) fn apply_entries(&self) -> Result<(), ToolkitError> {
        self.commit(false)?;
        if self.0.sample.use_alpha() {
            self.commit(true)?;
        }
        for sp in &self.0.spins {
            if sp.entry().get_text()?.trim().parse::<f64>().ok() != Some(sp.value()) {
                sp.update()?;
            }
        }
        Ok(())
    }

    fn input(&self, event: &GdkEvent, alpha: bool) -> Result<bool, ToolkitError> {
        use GdkEventType::*;
        let w = if alpha { self.0.strip.widget() } else { self.0.wheel.widget() };
        let a = w.allocation();
        let mut c = self.0.color.get();
        let mut hsv = c.hsv;
        let primary = event.get_button() == Some(GDK_BUTTON_PRIMARY);
        if let Some((_, before)) = self.0.drag.get()
            && (matches!(event.get_event_type(), GrabBroken | Unmap)
                || event.get_event_type() == KeyPress && key_name(event).as_deref() == Some("Escape"))
        {
            self.0.drag.set(None);
            w.grab_remove()?;
            self.update(before)?;
            return Ok(event.get_event_type() == KeyPress);
        }
        if event.get_event_type() == KeyPress {
            let Some(key) = key_name(event) else { return Ok(false) };
            let step =
                if event.get_state().unwrap_or(0) & crate::accelerator::ACCEL_SHIFT != 0 { 0.1 } else { 0.01 };
            let key = key.trim_start_matches("KP_");
            if alpha {
                c.rgba.alpha = match key {
                    "Home" => 1.,
                    "End" => 0.,
                    "Up" | "Left" => c.rgba.alpha + step,
                    "Down" | "Right" => c.rgba.alpha - step,
                    "Page_Up" | "Prior" => c.rgba.alpha + 0.1,
                    "Page_Down" | "Next" => c.rgba.alpha - 0.1,
                    _ => return Ok(false),
                }
                .clamp(0., 1.);
            } else {
                match key {
                    "Left" => hsv.saturation = (hsv.saturation - step).max(0.),
                    "Right" => hsv.saturation = (hsv.saturation + step).min(1.),
                    "Up" => hsv.value = (hsv.value + step).min(1.),
                    "Down" => hsv.value = (hsv.value - step).max(0.),
                    "Page_Up" | "Prior" => hsv.hue = (hsv.hue + step).rem_euclid(1.),
                    "Page_Down" | "Next" => hsv.hue = (hsv.hue - step).rem_euclid(1.),
                    _ => return Ok(false),
                }
                c.set_hsv(hsv)?;
            }
            self.update(c)?;
            return Ok(true);
        }
        let Some(p) = event.get_coords() else { return Ok(false) };
        let (x, y) = (p.x - f64::from(a.width) / 2., p.y - f64::from(a.height) / 2.);
        let part = match event.get_event_type() {
            ButtonPress if primary => {
                let part = if alpha {
                    Part::Alpha
                } else if x.hypot(y) <= DISC + 5. {
                    Part::Disc
                } else if x.hypot(y) <= CENTER {
                    Part::Hue
                } else {
                    return Ok(false);
                };
                w.grab_focus()?;
                w.grab_add()?;
                self.0.drag.set(Some((part, c)));
                part
            }
            MotionNotify => {
                let Some((part, _)) = self.0.drag.get() else { return Ok(false) };
                part
            }
            ButtonRelease if primary => {
                let Some((part, _)) = self.0.drag.take() else { return Ok(false) };
                w.grab_remove()?;
                part
            }
            _ => return Ok(false),
        };
        match part {
            Part::Alpha => {
                c.rgba.alpha = 1. - ((p.x - END) / (f64::from(a.width) - 2. * END).max(1.)).clamp(0., 1.)
            }
            Part::Hue => {
                if x != 0. || y != 0. {
                    hsv.hue = (0.5 + y.atan2(x) / TAU).rem_euclid(1.);
                }
            }
            Part::Disc => (hsv.saturation, hsv.value) = saturation_value(x, y),
        }
        if hsv != c.hsv {
            c.set_hsv(hsv)?;
        }
        self.update(c)?;
        Ok(true)
    }
}
