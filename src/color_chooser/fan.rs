//! Fan of paint strips with a hue dial and two painted paper sliders.
use super::artwork::{Brush, END};
use super::*;
use crate::theme::ThemeColor;
mod paint;

const WIDTH: i32 = 390;
const HEIGHT: i32 = 268;
const PIVOT: (f64, f64) = (195., 220.);
const SPACING: f64 = 7.2;
const TONES: [[u32; 6]; 16] = [
    [0xffffff, 0xfafafa, 0xf5f5f7, 0xeeeff1, 0xdfe1e6, 0xc9ccd2], // White
    [0xffb4f8, 0xf97fe8, 0xea36d8, 0xc013b2, 0x910590, 0x620063], // Magenta
    [0xffb6bc, 0xff8189, 0xff4654, 0xe80032, 0xb2001e, 0x730019], // Red
    [0xffcaa6, 0xffa676, 0xff7938, 0xfc510d, 0xc03f07, 0x822806], // Orange
    [0xefd2b0, 0xdfa676, 0xc87a42, 0x99542e, 0x6d321d, 0x492114], // Earth
    [0xf9d996, 0xeeb951, 0xcc952d, 0xb07715, 0x885112, 0x65400c], // Yellow ochre
    [0xffe5a0, 0xffd048, 0xffaf00, 0xe98e00, 0xb46702, 0x814301], // Gold
    [0xfff7aa, 0xffee49, 0xffdf00, 0xe4bc00, 0xab9200, 0x716200], // Yellow
    [0xdcffa6, 0xbbf14d, 0x90dc17, 0x69b300, 0x488500, 0x35660c], // Lime
    [0xaff9bc, 0x6be789, 0x26cf55, 0x00a537, 0x008529, 0x04601e], // Green
    [0x99f9df, 0x47ecc7, 0x00c9a1, 0x00ab84, 0x057e68, 0x075f53], // Teal
    [0x90f1ff, 0x46dcfa, 0x00bce1, 0x008eae, 0x006b8c, 0x03556f], // Cyan
    [0xb3d5ff, 0x73b5ff, 0x3877cf, 0x0b60be, 0x064395, 0x042d70], // Azure
    [0xadc0ff, 0x748cff, 0x394feb, 0x233bd7, 0x1a29a9, 0x131d75], // Ultramarine
    [0xdabaff, 0xb581ff, 0x8e42fb, 0x7221db, 0x5113ad, 0x3c0c80], // Violet
    [0x777984, 0x595b64, 0x393a43, 0x23242a, 0x121318, 0x000000], // Black
];

fn angle(slot: usize) -> f64 {
    slot as f64 * SPACING - 54.
}
fn polar(x: f64, y: f64) -> f64 {
    (x - PIVOT.0).atan2(PIVOT.1 - y).to_degrees()
}

#[derive(Clone, Copy, PartialEq)]
struct Paint {
    h: f64,
    s: f64,
    l: f64,
    rgba: GdkRgba,
}
impl Paint {
    fn from_rgba(rgba: GdkRgba) -> Result<Self, ToolkitError> {
        let hsv = rgb_to_hsv(rgba)?;
        let d = hsv.saturation * hsv.value;
        let l = hsv.value - d / 2.;
        let s = if d == 0. { 0. } else { (d / (1. - (2. * l - 1.).abs())).min(1.) };
        Ok(Self { h: hsv.hue * 360., s, l, rgba })
    }
    fn rgb(self, l: f64) -> [f64; 3] {
        let a = self.s * l.min(1. - l);
        [0., 8., 4.].map(|n| {
            let k = (n + self.h / 30.) % 12.;
            l - a * (k - 3.).min(9. - k).clamp(-1., 1.)
        })
    }
    fn values(self) -> [u32; 3] {
        [scale_round(self.l, 100.), self.h.round() as u32 % 360, scale_round(self.rgba.alpha, 100.)]
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Deck {
    order: [usize; 16],
    active: usize,
    shade: usize,
    moving: Option<(usize, f64)>,
}
impl Deck {
    fn position(self, i: usize) -> usize {
        self.order.iter().position(|&v| v == i).unwrap()
    }
    fn reorder(&mut self, i: usize, to: usize) {
        let from = self.position(i);
        if from < to { self.order[from..=to].rotate_left(1) } else { self.order[to..=from].rotate_right(1) }
    }
    fn match_color(&mut self, c: Paint) {
        self.active = if c.s < 0.06 {
            if c.l > 0.55 { 0 } else { 15 }
        } else {
            (1..15)
                .min_by_key(|&i| {
                    let rgb = ThemeColor::from_hex(TONES[i][2]).gdk_rgba();
                    let h = rgb_to_hsv(rgb).unwrap().hue * 360.;
                    (((h - c.h + 540.) % 360. - 180.).abs() * 1000.) as u32
                })
                .unwrap()
        };
        self.match_shade(c.l)
    }
    fn match_shade(&mut self, l: f64) {
        self.shade = (0..6)
            .min_by_key(|&j| {
                let p = ThemeColor::from_hex(TONES[self.active][j]);
                let max = p.red.max(p.green).max(p.blue);
                let min = p.red.min(p.green).min(p.blue);
                ((f64::from(max) + f64::from(min) - 510. * l).abs() * 100.) as u32
            })
            .unwrap()
    }
}

#[derive(Clone, Copy)]
enum Part {
    Card(usize, usize),
    Hue,
    Slider(usize),
}
#[derive(Clone, Copy)]
struct Drag {
    part: Part,
    start: (f64, f64),
    before: Paint,
    deck: Deck,
}

#[doc(hidden)]
pub struct PickerInner {
    body: WidgetBox,
    canvas: crate::EventBox,
    fields: [Entry; 3],
    chip: ColorSwatch,
    hex: Entry,
    strips: [crate::EventBox; 2],
    color: Cell<Paint>,
    deck: Cell<Deck>,
    drag: Cell<Option<Drag>>,
    changed: Signal<GdkRgba>,
    editor: RefCell<Option<(DialogWindow, Entry)>>,
    art: RefCell<paint::Artwork>,
}

/// A fan of reorderable paint strips for exploring colors. Drag the center disc for hue
/// and saturation, or double-click to enter a precise RGB or RGBA hex value.
#[derive(Clone)]
pub struct ColorFan(Rc<PickerInner>);
crate::impl_rc_handle!(ColorFan => PickerInner);
impl WidgetObject for ColorFan {
    fn widget_state(&self) -> WidgetState {
        self.widget()
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.0.body.show_all_children()
    }
}

impl ColorFan {
    pub fn new() -> Result<Self, ToolkitError> {
        use BoxOrientation::*;
        let body = WidgetBox::new(Vertical, 8);
        body.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
        body.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        let canvas = artwork::control()?;
        let w = canvas.widget();
        w.set_size_request(WIDTH, HEIGHT);
        w.set_can_focus(true)?;
        set_a11y_name(&w, "Paint strips and color controls")?;
        let color = Paint::from_rgba(ThemeColor::from_hex(TONES[12][2]).gdk_rgba())?;
        let fan = crate::fixed::Fixed::new();
        fan.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
        fan.put(&OwnedWidget::new(canvas.clone()), 0, 0)?;
        let hue = WidgetBox::new(Horizontal, 4);
        let degrees = Entry::numeric_readout(4)?;
        set_a11y_name(&degrees.widget(), "Hue")?;
        hue.add(OwnedWidget::new(Label::new("Hue")))?;
        hue.add(OwnedWidget::new(degrees.clone()))?;
        fan.put(&OwnedWidget::new(hue), 37, 212)?;

        let chip = paint::chip(color.rgba)?;
        let hex = Entry::numeric_readout(9)?;
        hex.editable().set_editable(false);
        hex.set_text(&hex_text(color.rgba))?;
        set_a11y_name(&hex.widget(), "Selected RGB")?;
        let sample = WidgetBox::new(Vertical, 0);
        sample.add(OwnedWidget::new(chip.clone()))?;
        sample.add(OwnedWidget::new(hex.clone()))?;
        fan.put(&OwnedWidget::new(sample), 260, 185)?;
        body.add(OwnedWidget::new(fan))?;
        let heading = SectionHeading::new("Lightness & Opacity");
        heading.widget().set_size_request(-1, 22);
        body.add(heading.into_owned_widget())?;
        let rows = WidgetBox::new(Vertical, 16);
        let strips = [artwork::control()?, artwork::control()?];
        let percent = || -> Result<Entry, ToolkitError> {
            let e = Entry::with_fixed_metrics("", |c| c)?;
            e.set_width_chars(4);
            e.set_alignment(0.5);
            e.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
            Ok(e)
        };
        let fields = [percent()?, degrees, percent()?];
        for (i, name) in ["Lightness", "Opacity"].into_iter().enumerate() {
            let row = WidgetBox::new(Horizontal, 9);
            let strip = &strips[i];
            strip.widget().set_size_request(160, 40);
            strip.widget().set_can_focus(true)?;
            set_a11y_name(&strip.widget(), name)?;
            set_a11y_name(&fields[2 * i].widget(), name)?;
            row.pack_start(OwnedWidget::new(strip.clone()), true, true, 0)?;
            row.pack_start(OwnedWidget::new(fields[2 * i].clone()), false, true, 0)?;
            rows.add(OwnedWidget::new(row))?;
        }
        body.add(OwnedWidget::new(rows))?;
        let picker = Self(Rc::new(PickerInner {
            body,
            canvas,
            fields,
            chip,
            hex,
            strips,
            color: Cell::new(color),
            deck: Cell::new(Deck { order: std::array::from_fn(|i| i), active: 12, shade: 2, moving: None }),
            drag: Cell::default(),
            changed: Signal::new(),
            editor: RefCell::default(),
            art: RefCell::default(),
        }));
        let weak = picker.downgrade();
        w.connect_draw(move |e| weak.upgrade().is_some_and(|a| a.paint(&e.context).is_ok()))?;
        let weak = picker.downgrade();
        w.connect_event(move |e| weak.upgrade().is_some_and(|a| a.input(&e.event, None).unwrap_or(false)))?;
        let weak = picker.downgrade();
        picker.0.chip.connect_activated(move |_| {
            if let Some(a) = weak.upgrade() {
                let _ = a.open_editor();
            }
        });
        for (i, strip) in picker.0.strips.iter().enumerate() {
            let brush = RefCell::new(Brush::default());
            let weak = picker.downgrade();
            strip.widget().connect_draw(move |e| {
                weak.upgrade().is_some_and(|a| {
                    let c = a.0.color.get();
                    let rgb = opaque_px(rgb_of(c.rgba));
                    let (fraction, pigment) =
                        if i == 0 { (c.l, opaque_px(c.rgb(0.5))) } else { (1. - c.rgba.alpha, rgb) };
                    brush.borrow_mut().draw(e, i == 1, fraction, pigment, rgb).is_ok()
                })
            })?;
            let weak = picker.downgrade();
            strip.widget().connect_event(move |e| {
                weak.upgrade().is_some_and(|a| a.input(&e.event, Some(i)).unwrap_or(false))
            })?;
        }
        for (i, field) in picker.0.fields.iter().enumerate() {
            let weak = picker.downgrade();
            field.connect_activate(move |_| {
                if let Some(a) = weak.upgrade() {
                    let _ = a.commit(i);
                }
            });
            let weak = picker.downgrade();
            field.widget().connect_specific_event(WidgetEventKind::FocusOut, move |_| {
                if let Some(a) = weak.upgrade() {
                    let _ = a.commit(i);
                }
                false
            })?;
            let weak = picker.downgrade();
            field.widget().connect_event(move |e| {
                let Some(a) = weak.upgrade() else { return false };
                if e.event.get_event_type() != GdkEventType::KeyPress {
                    return false;
                }
                let delta = match key_name(&e.event).as_deref() {
                    Some("Up") => 1,
                    Some("Down") => -1,
                    _ => return false,
                };
                a.step(i, delta).is_ok()
            })?;
        }
        for (i, v) in color.values().into_iter().enumerate() {
            picker.update_field(i, v)?;
        }
        Ok(picker)
    }
    pub fn widget(&self) -> WidgetState {
        self.0.body.widget()
    }
    pub fn get_rgba(&self) -> GdkRgba {
        self.0.color.get().rgba
    }
    pub fn set_rgba(&self, c: GdkRgba) -> Result<(), ToolkitError> {
        let c = clamped(c)?;
        let old = self.0.color.get();
        if c == old.rgba {
            return Ok(());
        }
        let mut deck = self.0.deck.get();
        let color = if rgb_of(c) == rgb_of(old.rgba) {
            Paint { rgba: c, ..old }
        } else {
            let next = Paint::from_rgba(c)?;
            deck.match_color(next);
            next
        };
        self.update(color, deck)
    }
    crate::signal_methods! {pub connect connect_changed(&GdkRgba) => [0.changed];}
    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.changed.disconnect(id)
    }
    fn update_field(&self, i: usize, v: u32) -> Result<(), ToolkitError> {
        let unit = if i == 1 { "°" } else { "%" };
        self.0.fields[i].set_text(&format!("{v}{unit}"))
    }
    fn update(&self, c: Paint, deck: Deck) -> Result<(), ToolkitError> {
        let old = self.0.color.replace(c);
        let prev = self.0.deck.replace(deck);
        if old == c && prev == deck {
            return Ok(());
        }
        self.invalidate(prev, deck, old, c)?;
        for (i, (was, now)) in old.values().into_iter().zip(c.values()).enumerate() {
            if was != now {
                self.update_field(i, now)?;
            }
        }
        if old.rgba != c.rgba {
            self.0.changed.emit(&c.rgba);
        }
        Ok(())
    }
    fn commit(&self, i: usize) -> Result<(), ToolkitError> {
        let text = self.0.fields[i].get_text()?;
        if let Ok(v) = text.trim().trim_end_matches(['%', '°']).parse::<i32>()
            && v != self.0.color.get().values()[i] as i32
        {
            self.adjust(i, v.clamp(0, if i == 1 { 359 } else { 100 }))?;
        }
        self.update_field(i, self.0.color.get().values()[i])
    }
    fn adjust(&self, i: usize, v: i32) -> Result<(), ToolkitError> {
        let mut c = self.0.color.get();
        let mut deck = self.0.deck.get();
        let fraction = f64::from(v.clamp(0, 100)) / 100.;
        if (i == 0 && c.l == fraction) || (i == 1 && c.h == f64::from(v.rem_euclid(360))) {
            return Ok(());
        }
        match i {
            0 => {
                c.l = fraction;
                deck.match_shade(c.l);
            }
            1 => {
                c.h = f64::from(v.rem_euclid(360));
                deck.match_color(c);
            }
            _ => {
                c.rgba.alpha = fraction;
                return self.update(c, deck);
            }
        }
        self.tune(c, deck)
    }
    fn step(&self, i: usize, delta: i32) -> Result<(), ToolkitError> {
        self.adjust(i, self.0.color.get().values()[i] as i32 + delta)
    }
    fn tune(&self, mut c: Paint, deck: Deck) -> Result<(), ToolkitError> {
        let [r, g, b] = c.rgb(c.l);
        c.rgba = GdkRgba::new(r, g, b, c.rgba.alpha);
        self.update(c, deck)
    }
    fn choose(&self, i: usize, j: usize) -> Result<(), ToolkitError> {
        let mut deck = self.0.deck.get();
        deck.active = i;
        deck.shade = j;
        let mut color = ThemeColor::from_hex(TONES[i][j]).gdk_rgba();
        color.alpha = self.get_rgba().alpha;
        self.update(Paint::from_rgba(color)?, deck)
    }
    fn downgrade(&self) -> crate::handle::WeakHandle<Self> {
        crate::handle::RcHandle::downgrade(self)
    }

    /// Wrap an unparented picker in a standard Select / Cancel dialog.
    pub fn dialog(&self, parent: Option<&Window>) -> Result<DialogWindow, ToolkitError> {
        picker_dialog(parent, "Choose a color", OwnedWidget::new(self.clone()), "_Select")
    }
    /// Open the exact color entry. Six-digit input retains the current opacity.
    pub fn open_editor(&self) -> Result<DialogWindow, ToolkitError> {
        let existing = self.0.editor.borrow().clone();
        let (dialog, field) = if let Some(pair) = existing.filter(|p| !p.0.window().widget().is_destroyed()) {
            pair
        } else {
            let field = Entry::new("")?;
            field.set_placeholder_text(Some("#RRGGBB or #RRGGBBAA"))?;
            field.set_activates_default(true);
            set_a11y_name(&field.widget(), "Hex color")?;
            let parent = self.widget().containing_window()?;
            let d = picker_dialog(parent.as_ref(), "Hex color", OwnedWidget::new(field.clone()), "_Apply")?;

            let weak = d.downgrade();
            field.editable().connect_text_changed(move |change| {
                if let Some(d) = weak.upgrade() {
                    let _ = d.set_response_sensitive(ResponseId::OK, parse(&change.text, 1.).is_some());
                }
            });
            let weak = self.downgrade();
            d.connect_response(move |(dialog, r)| {
                if *r == ResponseId::OK
                    && let Some(a) = weak.upgrade()
                {
                    let text = a.0.editor.borrow().as_ref().and_then(|(_, e)| e.get_text().ok());
                    let Some(c) = text.and_then(|t| parse(&t, a.get_rgba().alpha)) else { return };
                    let _ = a.set_rgba(c);
                }
                let _ = dialog.window().widget().set_visible(false);
            });
            self.0.editor.replace(Some((d.clone(), field.clone())));
            (d, field)
        };
        let c = self.get_rgba();
        let mut text = hex_text(c);
        if c.alpha < 1. {
            text.push_str(&format!("{:02X}", scale_round(c.alpha, 255.)));
        }
        field.set_text(&text)?;
        dialog.window().widget().show_all()?;
        field.widget().grab_focus()?;
        field.select_all()?;
        Ok(dialog)
    }

    fn input(&self, event: &GdkEvent, slider: Option<usize>) -> Result<bool, ToolkitError> {
        use GdkEventType::*;
        let w = slider.map_or(&self.0.canvas, |i| &self.0.strips[i]).widget();
        let point = || event.get_coords().map(|p| (p.x, p.y));
        let primary = event.get_button() == Some(GDK_BUTTON_PRIMARY);
        let deck = self.0.deck.get();
        match event.get_event_type() {
            ButtonPress | DoubleButtonPress if primary => {
                let Some(start) = point() else { return Ok(false) };
                let Some(part) = slider.map(Part::Slider).or_else(|| deck.hit(start)) else { return Ok(false) };
                w.ensure_interactive()?;
                if event.get_event_type() == DoubleButtonPress {
                    if self.0.drag.take().is_some() {
                        w.grab_remove()?;
                    }
                    self.open_editor()?;
                } else {
                    w.grab_focus()?;
                    w.grab_add()?;
                    let drag = Drag { part, start, before: self.0.color.get(), deck };
                    self.0.drag.set(Some(drag));
                    if slider.is_some() {
                        self.move_to(drag, start)?;
                    }
                }
            }
            MotionNotify => {
                let (Some(drag), Some(p)) = (self.0.drag.get(), point()) else { return Ok(false) };
                if !matches!(drag.part, Part::Card(..))
                    || deck.moving.is_some()
                    || (p.0 - drag.start.0).hypot(p.1 - drag.start.1) >= 4.
                {
                    self.move_to(drag, p)?;
                }
            }
            ButtonRelease if primary => {
                let Some(drag) = self.0.drag.take() else { return Ok(false) };
                w.grab_remove()?;
                match drag.part {
                    Part::Card(i, j) if deck.moving.is_none() => self.choose(i, j)?,
                    Part::Card(..) => self.update(self.0.color.get(), Deck { moving: None, ..deck })?,
                    _ => {
                        if let Some(p) = point() {
                            self.move_to(drag, p)?;
                        }
                    }
                }
            }
            GrabBroken | Unmap | KeyPress
                if self.0.drag.get().is_some()
                    && (event.get_event_type() != KeyPress || key_name(event).as_deref() == Some("Escape")) =>
            {
                let drag = self.0.drag.take().unwrap();
                w.grab_remove()?;
                self.update(drag.before, drag.deck)?;
                return Ok(event.get_event_type() == KeyPress);
            }
            Scroll => {
                use crate::gdk_event::GdkScrollDirection::*;
                let i = match slider {
                    Some(i) => 2 * i,
                    None if matches!(point().and_then(|p| deck.hit(p)), Some(Part::Hue)) => 1,
                    _ => return Ok(false),
                };
                let delta = match event.get_scroll_direction() {
                    Some(Right) if i == 2 => -1,
                    Some(Left) if i == 2 => 1,
                    Some(Up | Right) => 1,
                    Some(Down | Left) => -1,
                    _ => {
                        let Some(p) = event.get_scroll_deltas().filter(|p| p.y != 0.) else { return Ok(false) };
                        -p.y.signum() as i32
                    }
                };
                self.step(i, delta)?;
            }
            KeyPress => {
                let Some(key) = key_name(event) else { return Ok(false) };
                let key = key.trim_start_matches("KP_");
                if let Some(i) = slider {
                    let dir = if i == 0 { 1 } else { -1 };
                    let field = 2 * i;
                    match key {
                        "Left" => self.step(field, -dir)?,
                        "Right" => self.step(field, dir)?,
                        "Up" => self.step(field, 1)?,
                        "Down" => self.step(field, -1)?,
                        "Home" => self.adjust(field, if i == 0 { 0 } else { 100 })?,
                        "End" => self.adjust(field, if i == 0 { 100 } else { 0 })?,
                        "Page_Up" | "Prior" => self.step(field, 10)?,
                        "Page_Down" | "Next" => self.step(field, -10)?,
                        _ => return Ok(false),
                    }
                    return Ok(true);
                }
                match key {
                    "Return" | "Enter" | "space" => {
                        self.open_editor()?;
                    }
                    "Left" | "Right" => {
                        let step = if key.ends_with("Left") { -1 } else { 1 };
                        let slot = deck.position(deck.active) as i32 + step;
                        if event.get_state().unwrap_or_default() & crate::accelerator::ACCEL_SHIFT != 0 {
                            if (1..15).contains(&deck.active) {
                                let mut next = deck;
                                next.reorder(deck.active, slot.clamp(1, 14) as usize);
                                self.update(self.0.color.get(), next)?;
                            }
                        } else {
                            self.choose(deck.order[slot.rem_euclid(16) as usize], deck.shade)?;
                        }
                    }
                    "Up" => self.choose(deck.active, deck.shade.saturating_sub(1))?,
                    "Down" => self.choose(deck.active, (deck.shade + 1).min(5))?,
                    _ => return Ok(false),
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    fn move_to(&self, d: Drag, (x, y): (f64, f64)) -> Result<(), ToolkitError> {
        let mut deck = d.deck;
        let mut c = d.before;
        match d.part {
            Part::Card(i, _) => {
                if i == 0 || i == 15 {
                    return Ok(());
                }
                let a = (angle(deck.position(i)) + polar(x, y) - polar(d.start.0, d.start.1)).clamp(-54., 54.);
                deck.reorder(i, (((a + 54.) / SPACING).round() as usize).clamp(1, 14));
                deck.moving = Some((i, a));
                self.update(c, deck)
            }
            Part::Hue => {
                c.h = (polar(x, y) + 180.) % 360.;
                c.s = ((x - PIVOT.0).hypot(y - PIVOT.1) / 32.).min(1.);
                deck.match_color(c);
                self.tune(c, deck)
            }
            Part::Slider(i) => {
                let width = self.0.strips[i].widget().allocation().width;
                let fraction = if i == 0 { c.l } else { 1. - c.rgba.alpha };
                let offset = d.start.0 - Brush::position(width, fraction);
                let x = if offset.abs() <= 7. {
                    if x == d.start.0 {
                        return self.update(c, deck);
                    }
                    x - offset
                } else {
                    x
                };
                let t = ((x - END) / (f64::from(width) - 2. * END).max(1.)).clamp(0., 1.);
                self.adjust(2 * i, scale_round(if i == 0 { t } else { 1. - t }, 100.) as i32)
            }
        }
    }
}

pub(super) fn picker_dialog(
    parent: Option<&Window>,
    title: &str,
    child: OwnedWidget,
    action: &str,
) -> Result<DialogWindow, ToolkitError> {
    let env = parent.map(Window::environment);
    let settings = parent.map(|p| p.widget().bound_settings()).transpose().map_err(err_src)?.flatten();
    let d = DialogWindow::with_preferences(Some(title), None, env.as_ref(), settings.as_ref())?;
    d.window().request_initial_hints(Some(crate::gdk_window::GdkWindowTypeHint::Dialog), Some(true));
    d.window().set_transient_for(parent)?;
    d.window().set_modal(true)?;
    d.window().set_resizable(false);
    child.widget_state().show_all()?;
    d.get_content_area().pack_start(child, true, true, 0).map_err(err_src)?;
    d.add_button("_Cancel", ResponseId::CANCEL)?;
    d.add_button(action, ResponseId::OK)?;
    d.set_default_response(ResponseId::OK)?;
    Ok(d)
}

pub(super) fn parse(text: &str, alpha: f64) -> Option<GdkRgba> {
    let s = text.trim();
    let raw = s.strip_prefix('#').unwrap_or(s);
    if !raw.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(raw, 16).ok()?;
    match raw.len() {
        6 => Some(GdkRgba { alpha, ..ThemeColor::from_hex(n).gdk_rgba() }),
        8 => Some(ThemeColor::from_hex_rgba(n).gdk_rgba()),
        _ => None,
    }
}
