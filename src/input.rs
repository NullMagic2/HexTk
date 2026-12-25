//! Module: hex_toolkit::input
//! Purpose: Route local pointer, activation and focused text input to weak widgets.
//! Created: 2026-10-05
//! Architecture: Caller bounds and explicit events drive local focus/capture and widget
//! activation. Concrete ancestry always gates targets. Selectable Labels share focused
//! scalar selection without editable text. Native input/focus is external.
//! Pointer focus gating derives from GTK3.24.52 gtkbutton.c multipress_pressed_cb,
//! GTK contributors, LGPL-2.0-or-later, independently translated for local routing.

use crate::check_button::WeakCheckButton;
use crate::entry::WeakEntry;
use crate::geometry::PixelRect;
use crate::identity::OwnerId;
use crate::radio_button::WeakRadioButton;
use crate::widget::{
    WeakButton, WeakLabel,
    WeakToggleButton,
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// A nonreusable target handle valid only in its issuing router.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct InputTargetId {
    owner: OwnerId,
    sequence: u64,
}


/// Registration-order focus traversal wraps and skips ineligible targets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FocusDirection {
    #[allow(dead_code)]
    Forward,
    #[allow(dead_code)]
    Backward,
}



#[derive(Clone)]
enum Target {
    #[allow(dead_code)]
    Label(WeakLabel),
    #[allow(dead_code)]
    Check(WeakCheckButton),
    #[allow(dead_code)]
    Radio(WeakRadioButton),
    #[allow(dead_code)]
    Entry(WeakEntry),
    #[allow(dead_code)]
    Button(WeakButton),
    #[allow(dead_code)]
    Toggle(WeakToggleButton),
}




struct Entry {
    #[allow(dead_code)]
    target: Target,
    #[allow(dead_code)]
    bounds: PixelRect,
}


struct State {
    #[allow(dead_code)]
    next_sequence: u64,
    #[allow(dead_code)]
    entries: BTreeMap<InputTargetId, Entry>,
    #[allow(dead_code)]
    focus: Option<InputTargetId>,
    #[allow(dead_code)]
    capture: Option<InputTargetId>,
}


/// Shared weak widget registry: destroyed targets cannot register; last registration wins
/// overlapping hits; focus wraps in registration order. Native keycodes are caller-owned.
#[derive(Clone)]
pub(crate) struct InputRouter {
    #[allow(dead_code)]
    owner: OwnerId,
    #[allow(dead_code)]
    state: Rc<RefCell<State>>,
}

impl Default for InputRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl InputRouter {
    pub fn new() -> Self {
        Self {
            owner: OwnerId::new(),
            state: Rc::new(RefCell::new(State {
                next_sequence: 0,
                entries: BTreeMap::new(),
                focus: None,
                capture: None,
            })),
        }
    }


























}


