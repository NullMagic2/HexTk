//! Module: hex_toolkit.radio_box
//! Purpose: Compose Base Frame, Grid layout, and mutually exclusive RadioButton controls into a
//! reusable RadioBox group widget with keyboard navigation and accessibility semantics.
//! Created: 2026-12-26
//! Architecture: Delegates all border/caption painting to Frame and all option layout to Grid,
//! enforcing single-change notifications, disabled skipping, and Home/End/Arrow/Space/Tab navigation.

#![deny(unsafe_code)]

use crate::accessibility::{AccessibleRelationType, AccessibleRole};
use crate::box_layout::BoxOrientation;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ClassHandlerSlot, EventControllerKey};
use crate::frame::{Frame, FrameRelief};
use crate::frame_layout::FrameInsets;
use crate::grid::{Grid, GridAttachment, GridChildId};
use crate::keysym::keyval_from_name;
use crate::label_decoration::LabelAlignment;
use crate::radio_button::RadioButton;
use crate::signal::Signal;
use crate::widget::{WidgetError, WidgetState};
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const RADIO_BOX_DEFAULT_PADDING_H_PX: i32 = 19;
const RADIO_BOX_DEFAULT_PADDING_TOP_PX: i32 = 6;
const RADIO_BOX_DEFAULT_PADDING_BOTTOM_PX: i32 = 11;
const RADIO_BOX_DEFAULT_ROW_SPACING_PX: u32 = 0;
const RADIO_BOX_DEFAULT_COL_SPACING_PX: u32 = 12;
const RADIO_BOX_HORIZONTAL_SPACING_PX: u32 = 30;

const NAV_MOD_MASK: u32 = crate::accelerator::ACCEL_SHIFT
    | crate::accelerator::ACCEL_CONTROL
    | crate::accelerator::ACCEL_ALT
    | crate::accelerator::ACCEL_MOD4
    | crate::accelerator::ACCEL_SUPER
    | crate::accelerator::ACCEL_HYPER
    | crate::accelerator::ACCEL_META;

struct RadioBoxOption {
    button: RadioButton,
    grid_id: GridChildId,
    _key_controller: EventControllerKey,
}

struct Inner {
    frame: Frame,
    grid: Grid,
    options: RefCell<Vec<RadioBoxOption>>,
    orientation: Cell<BoxOrientation>,
    columns: Cell<usize>,
    spacing_override: Cell<bool>,
    touch_target: Cell<bool>,
    selected: Cell<Option<usize>>,
    syncing: Cell<bool>,
    changed: Signal<Option<usize>>,
}

/// Framed group of mutually exclusive RadioButton options with keyboard navigation and a11y.
#[derive(Clone)]
pub struct RadioBox {
    inner: Rc<Inner>,
}

impl WidgetObject for RadioBox {
    fn widget_state(&self) -> WidgetState {
        self.frame().widget()
    }

    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.frame().show_all_children()
    }
}

impl RadioBox {
    pub fn new(caption: Option<&str>) -> Result<Self, ToolkitError> {
        let frame = Frame::new(caption)?;
        frame.set_relief(FrameRelief::Outline)?;
        frame.set_content_padding(FrameInsets {
            left: RADIO_BOX_DEFAULT_PADDING_H_PX,
            right: RADIO_BOX_DEFAULT_PADDING_H_PX,
            top: RADIO_BOX_DEFAULT_PADDING_TOP_PX,
            bottom: RADIO_BOX_DEFAULT_PADDING_BOTTOM_PX,
        })?;
        let grid = Grid::new();
        grid.set_row_spacing(RADIO_BOX_DEFAULT_ROW_SPACING_PX);
        grid.set_column_spacing(RADIO_BOX_DEFAULT_COL_SPACING_PX);
        grid.widget().set_expand(WidgetLayoutAxis::Horizontal, true)?;
        grid.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Fill);
        grid.widget().show()?;
        frame.set_content(Some(OwnedWidget::new(grid.clone())))?;
        if let Ok(acc) = frame.widget().get_accessible() {
            acc.set_role(AccessibleRole::PANEL);
            acc.set_name(caption);
        }
        Ok(Self {
            inner: Rc::new(Inner {
                frame,
                grid,
                options: RefCell::new(Vec::new()),
                orientation: Cell::new(BoxOrientation::Vertical),
                columns: Cell::new(1),
                spacing_override: Cell::new(false),
                touch_target: Cell::new(false),
                selected: Cell::new(None),
                syncing: Cell::new(false),
                changed: Signal::new(),
            }),
        })
    }

    pub fn frame(&self) -> Frame {
        self.inner.frame.clone()
    }

    pub fn widget(&self) -> WidgetState {
        self.inner.frame.widget()
    }

    pub fn caption(&self) -> Option<String> {
        self.inner.frame.label()
    }

    pub fn set_caption(&self, text: Option<&str>) -> Result<(), ToolkitError> {
        self.inner.frame.set_label(text)?;
        if let Ok(acc) = self.widget().get_accessible() {
            acc.set_name(text);
        }
        Ok(())
    }

    pub fn relief(&self) -> FrameRelief {
        self.inner.frame.relief()
    }

    pub fn set_relief(&self, relief: FrameRelief) -> Result<(), ToolkitError> {
        self.inner.frame.set_relief(relief)
    }

    pub fn caption_alignment(&self) -> LabelAlignment {
        self.inner.frame.caption_alignment()
    }

    pub fn set_caption_alignment(&self, alignment: LabelAlignment) {
        self.inner.frame.set_caption_alignment(alignment);
    }

    pub fn set_padding(&self, horizontal: i32, vertical: i32) -> Result<(), ToolkitError> {
        self.inner.frame.set_padding(horizontal, vertical)
    }

    pub fn set_content_padding(&self, insets: FrameInsets) -> Result<(), ToolkitError> {
        self.inner.frame.set_content_padding(insets)
    }

    pub fn set_corner_radius(&self, radius: Option<f64>) -> Result<(), ToolkitError> {
        self.inner.frame.set_corner_radius(radius)
    }

    pub fn orientation(&self) -> BoxOrientation {
        self.inner.orientation.get()
    }

    pub fn set_orientation(&self, orientation: BoxOrientation) -> Result<(), ToolkitError> {
        if self.inner.orientation.replace(orientation) != orientation {
            self.relayout()?;
        }
        Ok(())
    }

    pub fn columns(&self) -> usize {
        self.inner.columns.get()
    }

    pub fn set_columns(&self, columns: usize) -> Result<(), ToolkitError> {
        let clamped = columns.max(1);
        if self.inner.columns.replace(clamped) != clamped {
            self.relayout()?;
        }
        Ok(())
    }

    pub fn set_spacing(&self, spacing: u32) {
        self.inner.spacing_override.set(true);
        self.inner.grid.set_row_spacing(spacing);
        self.inner.grid.set_column_spacing(spacing);
    }

    pub fn set_row_spacing(&self, spacing: u32) {
        self.inner.grid.set_row_spacing(spacing);
    }

    pub fn set_column_spacing(&self, spacing: u32) {
        self.inner.spacing_override.set(true);
        self.inner.grid.set_column_spacing(spacing);
    }

    pub fn touch_target(&self) -> bool {
        self.inner.touch_target.get()
    }

    pub fn set_touch_target(&self, enabled: bool) {
        self.inner.touch_target.set(enabled);
        for opt in self.inner.options.borrow().iter() {
            opt.button.set_touch_target(enabled);
        }
    }

    pub fn len(&self) -> usize {
        self.inner.options.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.options.borrow().is_empty()
    }

    pub fn option(&self, index: usize) -> Option<RadioButton> {
        self.inner.options.borrow().get(index).map(|o| o.button.clone())
    }

    pub fn options(&self) -> Vec<RadioButton> {
        self.inner.options.borrow().iter().map(|o| o.button.clone()).collect()
    }

    pub fn selected(&self) -> Option<usize> {
        self.inner.selected.get()
    }

    pub fn selected_label(&self) -> Option<String> {
        let idx = self.selected()?;
        self.option(idx).map(|b| b.label())
    }

    /// Appends a new enabled radio option to the group and returns its zero-based index.
    pub fn add(&self, label: impl Into<String>) -> Result<usize, ToolkitError> {
        self.add_with_sensitivity(label, true)
    }

    /// Appends a new disabled radio option to the group and returns its zero-based index.
    pub fn add_disabled(&self, label: impl Into<String>) -> Result<usize, ToolkitError> {
        self.add_with_sensitivity(label, false)
    }

    fn add_with_sensitivity(&self, label: impl Into<String>, sensitive: bool) -> Result<usize, ToolkitError> {
        let first = self.inner.options.borrow().first().map(|o| o.button.clone());
        let radio = match first {
            Some(ref leader) => RadioButton::new_from(label, leader)?,
            None => RadioButton::new(label),
        };
        radio.set_touch_target(self.inner.touch_target.get());
        radio.widget().set_sensitive(sensitive)?;
        let horizontal_row = self.inner.orientation.get() == BoxOrientation::Horizontal && self.inner.columns.get() == 1;
        radio.widget().set_alignment(
            WidgetLayoutAxis::Horizontal,
            if horizontal_row { WidgetAlignment::Start } else { WidgetAlignment::Fill },
        );
        radio.widget().set_expand(WidgetLayoutAxis::Horizontal, !horizontal_row)?;
        radio.widget().show()?;

        if let (Ok(group_acc), Ok(opt_acc)) = (self.widget().get_accessible(), radio.widget().get_accessible()) {
            opt_acc.set_role(AccessibleRole::RADIO_BUTTON);
            opt_acc.add_relationship(AccessibleRelationType::MemberOf, &group_acc);
        }

        let index = self.inner.options.borrow().len();
        let (col, row) = self.grid_cell_for(index);
        let att = GridAttachment::new(col, row, 1, 1)?;
        let grid_id = self.inner.grid.attach_object(OwnedWidget::new(radio.clone()), att)?;

        let weak = Rc::downgrade(&self.inner);
        radio.connect_toggled(move |change| {
            if change.current
                && let Some(inner) = weak.upgrade()
            {
                let group = RadioBox { inner };
                group.on_member_activated(index);
            }
        })?;

        let key_controller = EventControllerKey::new(&radio.widget())?;
        key_controller.controller().run_as_class_handler(ClassHandlerSlot::BeforeChainUp);
        let weak_k = Rc::downgrade(&self.inner);
        key_controller.connect_key_pressed(move |ev| {
            let Some(inner) = weak_k.upgrade() else { return false; };
            RadioBox { inner }.handle_key_press_from(index, ev.keyval, ev.state).unwrap_or(false)
        });

        self.inner.options.borrow_mut().push(RadioBoxOption {
            button: radio.clone(),
            grid_id,
            _key_controller: key_controller,
        });

        if index == 0 && sensitive {
            self.inner.selected.set(Some(0));
        } else if index == 0 && !sensitive {
            self.inner.selected.set(None);
        }
        self.update_grid_homogeneity();
        Ok(index)
    }

    pub fn set_option_sensitive(&self, index: usize, sensitive: bool) -> Result<(), ToolkitError> {
        let opt = self
            .option(index)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "radio box: invalid option index"))?;
        opt.widget().set_sensitive(sensitive)?;
        Ok(())
    }

    /// Programmatically selects option at index using the same logic as user activation.
    /// Emits at most one change notification per actual selection change; ignores disabled options.
    pub fn set_selected(&self, index: usize) -> Result<(), ToolkitError> {
        let opt = self
            .option(index)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "radio box: invalid option index"))?;
        if !opt.widget().is_effectively_sensitive() {
            return Ok(());
        }
        if self.inner.selected.get() == Some(index) && opt.is_active() {
            return Ok(());
        }
        self.inner.syncing.set(true);
        let res = opt.set_active(true);
        self.inner.syncing.set(false);
        res?;
        if self.inner.selected.replace(Some(index)) != Some(index) {
            self.inner.changed.emit(&Some(index));
        }
        Ok(())
    }

    /// Dispatches a keyboard press (Arrows, Home, End, Space, Tab/Shift+Tab) on the radio group.
    pub fn handle_key_press(&self, keyval: u32, modifiers: u32) -> Result<bool, ToolkitError> {
        let focused = self
            .inner
            .options
            .borrow()
            .iter()
            .position(|o| o.button.widget().is_focus())
            .or_else(|| self.inner.selected.get())
            .unwrap_or(0);
        self.handle_key_press_from(focused, keyval, modifiers)
    }

    fn handle_key_press_from(&self, current: usize, keyval: u32, modifiers: u32) -> Result<bool, ToolkitError> {
        let mods = modifiers & NAV_MOD_MASK;
        let is_tab = keyval == keyval_from_name("Tab") || keyval == keyval_from_name("ISO_Left_Tab");
        if is_tab {
            // Allow Tab / Shift+Tab to enter or leave the group via standard focus traversal.
            return Ok(false);
        }
        if mods != 0 {
            return Ok(false);
        }
        if keyval == keyval_from_name("space") || keyval == keyval_from_name("KP_Space") {
            self.set_selected(current)?;
            return Ok(true);
        }
        if keyval == keyval_from_name("Home") || keyval == keyval_from_name("KP_Home") {
            if let Some(first) = self.first_enabled() {
                self.focus_and_select(first)?;
            }
            return Ok(true);
        }
        if keyval == keyval_from_name("End") || keyval == keyval_from_name("KP_End") {
            if let Some(last) = self.last_enabled() {
                self.focus_and_select(last)?;
            }
            return Ok(true);
        }
        let step = if keyval == keyval_from_name("Down")
            || keyval == keyval_from_name("KP_Down")
            || keyval == keyval_from_name("Right")
            || keyval == keyval_from_name("KP_Right")
        {
            Some(1isize)
        } else if keyval == keyval_from_name("Up")
            || keyval == keyval_from_name("KP_Up")
            || keyval == keyval_from_name("Left")
            || keyval == keyval_from_name("KP_Left")
        {
            Some(-1isize)
        } else {
            None
        };
        let Some(delta) = step else {
            return Ok(false);
        };
        if let Some(next) = self.next_enabled_from(current, delta) {
            self.focus_and_select(next)?;
        }
        Ok(true)
    }

    fn focus_and_select(&self, index: usize) -> Result<(), ToolkitError> {
        if let Some(opt) = self.option(index) {
            let _ = opt.widget().grab_focus();
        }
        self.set_selected(index)
    }

    fn first_enabled(&self) -> Option<usize> {
        self.inner
            .options
            .borrow()
            .iter()
            .position(|o| o.button.widget().is_effectively_sensitive())
    }

    fn last_enabled(&self) -> Option<usize> {
        self.inner
            .options
            .borrow()
            .iter()
            .rposition(|o| o.button.widget().is_effectively_sensitive())
    }

    fn next_enabled_from(&self, start: usize, delta: isize) -> Option<usize> {
        let opts = self.inner.options.borrow();
        let len = opts.len();
        if len == 0 {
            return None;
        }
        for offset in 1..=len {
            let idx = (start as isize + delta * offset as isize).rem_euclid(len as isize) as usize;
            if opts[idx].button.widget().is_effectively_sensitive() {
                return Some(idx);
            }
        }
        None
    }

    fn on_member_activated(&self, index: usize) {
        if self.inner.syncing.get() {
            return;
        }
        if self.inner.selected.replace(Some(index)) != Some(index) {
            self.inner.changed.emit(&Some(index));
        }
    }

    fn grid_cell_for(&self, index: usize) -> (i32, i32) {
        let cols = self.inner.columns.get().max(1);
        match (self.inner.orientation.get(), cols) {
            (BoxOrientation::Horizontal, 1) => (index as i32, 0),
            (_, c) => ((index % c) as i32, (index / c) as i32),
        }
    }

    fn update_grid_homogeneity(&self) {
        let cols = self.inner.columns.get();
        self.inner.grid.set_column_homogeneous(cols > 1);
    }

    fn relayout(&self) -> Result<(), ToolkitError> {
        let horizontal_row = self.inner.orientation.get() == BoxOrientation::Horizontal && self.inner.columns.get() == 1;
        if !self.inner.spacing_override.get() {
            let col_spacing = if horizontal_row {
                RADIO_BOX_HORIZONTAL_SPACING_PX
            } else {
                RADIO_BOX_DEFAULT_COL_SPACING_PX
            };
            self.inner.grid.set_column_spacing(col_spacing);
        }
        let entries: Vec<(RadioButton, GridChildId)> = self
            .inner
            .options
            .borrow()
            .iter()
            .map(|o| (o.button.clone(), o.grid_id))
            .collect();
        for (idx, (radio, id)) in entries.into_iter().enumerate() {
            radio.widget().set_alignment(
                WidgetLayoutAxis::Horizontal,
                if horizontal_row { WidgetAlignment::Start } else { WidgetAlignment::Fill },
            );
            radio.widget().set_expand(WidgetLayoutAxis::Horizontal, !horizontal_row)?;
            let (col, row) = self.grid_cell_for(idx);
            self.inner.grid.set_attachment(id, GridAttachment::new(col, row, 1, 1)?)?;
        }
        self.update_grid_homogeneity();
        let _ = self.inner.grid.widget().queue_resize();
        Ok(())
    }

    pub fn downgrade(&self) -> WeakRadioBox {
        WeakRadioBox { inner: Rc::downgrade(&self.inner) }
    }

    crate::signal_methods! {
        pub connect connect_changed(&Option<usize>) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }
}

#[derive(Clone)]
pub struct WeakRadioBox {
    inner: Weak<Inner>,
}

impl WeakRadioBox {
    pub fn upgrade(&self) -> Option<RadioBox> {
        self.inner.upgrade().map(|inner| RadioBox { inner })
    }
}
