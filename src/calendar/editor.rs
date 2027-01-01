//! The standard calendar pairs a date grid with an editable, date-scoped entry.
//! Applications can load entries and persist changes using connect_entry_changed.
use super::*;
use crate::{
    ColorPalette, DialogIcon, Expander, ExpanderSlot, MessageDialog, TextView,
    box_layout::BoxOrientation::{Horizontal, Vertical},
    color::GdkRgba,
    combo_box::ComboBoxText,
    dialog::{DialogWindow, ResponseId},
    geometry::PixelDimensions,
    image::Image,
    label_decoration::SectionHeading,
    scrolled_window::ScrolledWindow,
    svg::SvgDocument,
    widget::Button,
    widget_box::WidgetBox,
    widget_layout::{WidgetLayoutAxis, WidgetMargins},
};

const REMINDERS: &[(Option<u32>, &str)] = &[
    (None, "None"),
    (Some(0), "At the event"),
    (Some(5), "5 minutes before"),
    (Some(10), "10 minutes before"),
    (Some(15), "15 minutes before"),
    (Some(30), "30 minutes before"),
    (Some(60), "1 hour before"),
    (Some(1440), "1 day before"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct CalendarEntry {
    pub details: String,
    pub color: GdkRgba,
    pub reminder_minutes: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CalendarChange {
    Saved(CalendarDate, CalendarEntry),
    Deleted(CalendarDate),
}

#[doc(hidden)]
pub struct Editor {
    body: WidgetBox,
    grid: CalendarGrid,
    colors: ColorPalette,
    reminder: ComboBoxText,
    details: TextView,
    scroll: ScrolledWindow,
    exp: Expander,
    save: Button,
    delete: Button,
    pending: RefCell<Option<MessageDialog>>,
    displayed: Cell<Option<CalendarDate>>,
    drafts: RefCell<BTreeMap<CalendarDate, CalendarEntry>>,
    changed: Signal<CalendarChange>,
}

/// Native calendar and event form. Use CalendarGrid for a standalone date picker.
#[derive(Clone)]
pub struct Calendar(Rc<Editor>);
crate::impl_rc_handle!(Calendar => Editor);
pub type WeakCalendar = crate::handle::WeakHandle<Calendar>;
impl std::ops::Deref for Calendar {
    type Target = CalendarGrid;
    fn deref(&self) -> &CalendarGrid {
        &self.0.grid
    }
}
impl WidgetObject for Calendar {
    fn widget_state(&self) -> WidgetState {
        self.widget()
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, ToolkitError> {
        self.0.body.show_all_children()
    }
}

fn trash_button() -> Result<Button, ToolkitError> {
    let b = Button::new_empty();
    let color = crate::theme::current_theme()
        .palette
        .status
        .destructive
        .to_css();
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M9 6V3h6v3M5 6l1 14q0 1 1 1h10q1 0 1-1l1-14M10 10v7M14 10v7"/></svg>"#
    );
    let pixels = SvgDocument::parse(svg.as_bytes())
        .map_err(render_err)?
        .render(44, 44, None)
        .map_err(render_err)?;
    let icon = Image::new_from_scaled_pixels(Arc::new(pixels), PixelDimensions::new(22, 22)?)?;
    icon.widget().set_visible(true)?;
    b.set_image(Some(&icon))?;
    b.set_always_show_image(true)?;
    b.widget().set_tooltip_text(Some("Delete event"))?;
    b.widget()
        .get_accessible()
        .map_err(render_err)?
        .set_name(Some("Delete event"));
    b.widget().set_size_request(46, 40);
    b.widget().set_no_show_all(true)?;
    Ok(b)
}

impl Calendar {
    pub fn new() -> Result<Self, ToolkitError> {
        Self::build(CalendarGrid::new()?)
    }
    pub fn with_date(date: CalendarDate, week_start: u32) -> Result<Self, ToolkitError> {
        Self::build(CalendarGrid::with_date(date, week_start)?)
    }
    fn build(grid: CalendarGrid) -> Result<Self, ToolkitError> {
        let body = WidgetBox::new(Horizontal, 22);
        body.widget().set_margins(WidgetMargins {
            left: 20,
            right: 20,
            top: 16,
            bottom: 20,
        });
        body.pack_start(OwnedWidget::new(grid.clone()), true, true, 0)?;
        let side = WidgetBox::new(Vertical, 12);
        side.widget().set_size_request(304, -1);
        body.pack_start(OwnedWidget::new(side.clone()), false, true, 0)?;
        let colors = ColorPalette::new(&[
            ("Blue", GdkRgba::parse("#0879ed").map_err(render_err)?),
            ("Teal", GdkRgba::parse("#00bbbc").map_err(render_err)?),
            ("Gold", GdkRgba::parse("#f6cc64").map_err(render_err)?),
            ("Coral", GdkRgba::parse("#ffab93").map_err(render_err)?),
            ("Violet", GdkRgba::parse("#7354da").map_err(render_err)?),
        ])?;
        let reminder = ComboBoxText::new()?;
        for &(_, name) in REMINDERS {
            reminder.append_text(name)?;
        }
        reminder.widget().set_size_request(-1, 38);
        for (label, control) in [
            ("Event color", OwnedWidget::new(colors.clone())),
            ("Reminder", OwnedWidget::new(reminder.clone())),
        ] {
            let section = WidgetBox::new(Vertical, 7);
            let heading = SectionHeading::new(label);
            heading.widget().set_size_request(-1, 25);
            section.pack_start(heading.into_owned_widget(), false, true, 0)?;
            section.pack_start(control, false, true, 0)?;
            side.pack_start(OwnedWidget::new(section), false, true, 0)?;
        }
        let details = TextView::new()?;
        details.set_pixels_inside_wrap(2);
        details.set_pixels_below_lines(4);

        let scroll = ScrolledWindow::new()?;
        scroll.set_min_content_height(112);
        scroll
            .widget()
            .set_expand(WidgetLayoutAxis::Vertical, true)?;
        scroll.widget().set_margin_top(7);
        scroll.add(OwnedWidget::new(details.clone()))?;
        let exp = Expander::new(None)?;
        let heading = SectionHeading::new("Details");
        heading.widget().set_size_request(-1, 25);
        heading.widget().set_margin_start(6);
        exp.set_label_widget(Some(heading.into_owned_widget()))?;
        exp.set_label_fill(true)?;
        exp.set_child(
            ExpanderSlot::Content,
            Some(OwnedWidget::new(scroll.clone())),
        )?;
        exp.set_expanded(true)?;
        side.pack_start(OwnedWidget::new(exp.clone()), true, true, 0)?;
        let actions = WidgetBox::new(Horizontal, 12);
        let save = Button::new("Save");
        save.widget().set_size_request(104, 40);
        let delete = trash_button()?;
        actions.pack_end(OwnedWidget::new(delete.clone()), false, true, 0)?;
        actions.pack_end(OwnedWidget::new(save.clone()), false, true, 0)?;
        side.pack_end(OwnedWidget::new(actions), false, true, 0)?;
        let c = Self(Rc::new(Editor {
            body,
            grid,
            colors,
            reminder,
            details,
            scroll,
            exp,
            save,
            delete,
            pending: RefCell::default(),
            displayed: Cell::new(None),
            drafts: RefCell::default(),
            changed: Signal::new(),
        }));
        let weak = c.downgrade();
        c.widget()
            .set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new))?;
        let weak = c.downgrade();
        c.0.grid.connect_event(move |ev| {
            if matches!(
                ev.kind,
                CalendarEventKind::DaySelected | CalendarEventKind::MonthChanged
            ) && let Some(c) = weak.upgrade()
            {
                c.retain(c.switch_date());
            }
        });
        let weak = c.downgrade();
        c.0.save.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.retain(c.save_entry());
            }
        })?;
        let weak = c.downgrade();
        c.0.delete.connect_clicked(move |_| {
            if let Some(c) = weak.upgrade() {
                c.retain(c.request_delete().map(|_| ()));
            }
        })?;
        let weak = c.downgrade();
        c.widget().connect_changed(move |change| {
            if matches!(change, WidgetChange::Destroyed)
                && let Some(c) = weak.upgrade()
            {
                let pending = c.0.pending.take();
                if let Some(msg) = pending {
                    msg.dialog().window().widget().destroy();
                }
                c.0.changed.disconnect_all();
            }
        })?;
        c.switch_date()?;
        Ok(c)
    }
    pub fn downgrade(&self) -> WeakCalendar {
        crate::handle::RcHandle::downgrade(self)
    }
    pub fn widget(&self) -> WidgetState {
        self.0.body.widget()
    }
    pub fn grid(&self) -> CalendarGrid {
        self.0.grid.clone()
    }
    pub fn details(&self) -> TextView {
        self.0.details.clone()
    }
    pub fn colors(&self) -> ColorPalette {
        self.0.colors.clone()
    }
    pub fn reminder(&self) -> ComboBoxText {
        self.0.reminder.clone()
    }
    pub fn save_button(&self) -> Button {
        self.0.save.clone()
    }
    pub fn delete_button(&self) -> Button {
        self.0.delete.clone()
    }
    pub fn details_expander(&self) -> Expander {
        self.0.exp.clone()
    }
    pub fn details_scroll(&self) -> ScrolledWindow {
        self.0.scroll.clone()
    }
    pub fn entry(&self, date: CalendarDate) -> Option<CalendarEntry> {
        self.inner.entries.borrow().get(&date).cloned()
    }
    crate::signal_methods! {
        pub connect connect_entry_changed(&CalendarChange) => [0.changed];
        pub disconnect disconnect_entry_changed => [0.changed];
    }
    fn read(&self) -> CalendarEntry {
        CalendarEntry {
            details: self.0.details.get_buffer().text(),
            color: self.0.colors.get_rgba(),
            reminder_minutes: self.0.reminder.active().and_then(|i| REMINDERS.get(i)?.0),
        }
    }
    fn switch_date(&self) -> Result<(), ToolkitError> {
        let date = self.date();
        if self.0.displayed.get() == Some(date) {
            return Ok(());
        }
        if let Some(prev) = self.0.displayed.replace(Some(date))
            && validate_day(prev).is_ok()
        {
            let draft = self.read();
            let changed = if let Some(saved) = self.inner.entries.borrow().get(&prev) {
                &draft != saved
            } else {
                !draft.details.is_empty()
                    || !self.0.colors.is_default()
                    || draft.reminder_minutes != Some(10)
            };
            if changed {
                self.0.drafts.borrow_mut().insert(prev, draft);
            }
        }
        self.load()
    }
    fn load(&self) -> Result<(), ToolkitError> {
        let date = self.date();
        let saved = self.entry(date);
        self.0.delete.widget().set_visible(saved.is_some())?;
        self.0
            .save
            .widget()
            .set_sensitive(validate_day(date).is_ok())?;
        let value = self.0.drafts.borrow_mut().remove(&date).or(saved);
        let buffer = self.0.details.get_buffer();
        let text = value.as_ref().map_or("", |v| &v.details);
        if buffer.snapshot().text() != text {
            buffer.set_text(text)?;
        }
        self.0.scroll.vscrollbar().set_value(0.)?;
        if let Some(v) = value {
            self.0.colors.set_rgba(v.color)?;
            self.0
                .reminder
                .set_active(REMINDERS.iter().position(|r| r.0 == v.reminder_minutes))?;
        } else {
            self.0.colors.select(0)?;
            self.0.reminder.set_active(Some(3))?;
        }
        Ok(())
    }
    pub fn set_entry(&self, date: CalendarDate, entry: CalendarEntry) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        validate_day(date)?;
        entry
            .color
            .to_profiled(crate::color::RgbProfile::Srgb)
            .map_err(render_err)?;
        if !REMINDERS.iter().any(|r| r.0 == entry.reminder_minutes) || entry.details.contains('\0')
        {
            return Err(cal_err(
                ErrorKind::InvalidArgument,
                "invalid calendar entry",
            ));
        }
        self.store(date, entry)?;
        if date == self.date() {
            self.load()?;
        }
        Ok(())
    }
    fn store(&self, date: CalendarDate, entry: CalendarEntry) -> Result<(), ToolkitError> {
        let color = entry.color;
        let old = self.inner.entries.borrow_mut().insert(date, entry);
        self.0.drafts.borrow_mut().remove(&date);
        if old.is_none_or(|v| v.color != color) {
            self.redraw_date(date)?;
        }
        Ok(())
    }
    pub fn save_entry(&self) -> Result<(), ToolkitError> {
        let date = self.date();
        let entry = self.read();
        self.widget().ensure_live()?;
        validate_day(date)?;
        self.store(date, entry.clone())?;
        self.0.delete.widget().set_visible(true)?;
        self.0.changed.emit(&CalendarChange::Saved(date, entry));
        Ok(())
    }
    pub fn request_delete(&self) -> Result<Option<DialogWindow>, ToolkitError> {
        if let Some(msg) = self.0.pending.borrow().as_ref() {
            return Ok(Some(msg.dialog()));
        }
        let date = self.date();
        let Some(original) = self.entry(date) else {
            return Ok(None);
        };
        let parent = self.widget().containing_window()?;
        let text = format!(
            "Delete the event on {} {}, {}?",
            self.inner.locale.standalone_months[date.month as usize], date.day, date.year
        );
        let message =
            MessageDialog::confirm_delete(parent.as_ref(), &text, "This action cannot be undone.")?;
        message.set_icon(Some(DialogIcon::Warning))?;
        let d = message.dialog();
        let win = d.window();
        win.set_default_size(460, 200);
        let weak = self.downgrade();
        win.widget().connect_changed(move |change| {
            if matches!(change, WidgetChange::Destroyed)
                && let Some(c) = weak.upgrade()
            {
                c.0.pending.take();
            }
        })?;
        let weak = self.downgrade();
        d.connect_response(move |(dialog, response)| {
            if *response == ResponseId::OK
                && let Some(c) = weak.upgrade()
                && c.entry(date).as_ref() == Some(&original)
            {
                c.inner.entries.borrow_mut().remove(&date);
                c.0.drafts.borrow_mut().remove(&date);
                if c.date() == date {
                    c.retain(c.load());
                }
                c.retain(c.redraw_date(date));
                c.0.changed.emit(&CalendarChange::Deleted(date));
            }
            dialog.window().widget().destroy();
        });
        self.0.pending.replace(Some(message));
        if let Err(err) = win.widget().show_all() {
            win.widget().destroy();
            return Err(err.into());
        }
        Ok(Some(d))
    }
}
