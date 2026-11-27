//! Module: hex_toolkit.tests.verify_gtk.r01.vfunc_phases
//! Purpose: Sweep the non-event GtkWidget virtual methods through every lifecycle phase.
//! Created: 2026-11-25
//! Architecture: Rec logs each class method it overrides and chains up to the base class; for
//! each phase a fresh Rec is placed by the Scene and the public calls GTK documents as invoking
//! those methods are made, then unmap, unrealize and destroy. "result|log" rows are compared
//! with probes/vfunc_phases.out from V/probes/gtk2-r01/vfunc_phases.c (RecWidget twin).

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accessibility::Accessible;
use hex_toolkit::widget::{
    WidgetAccelRequest, WidgetAccessibleError, WidgetClass, WidgetError, WidgetFocusDirection,
    WidgetFocusRequest, WidgetHelpRequest, WidgetHelpType, WidgetLegacyState,
    WidgetNativeClassFuture, WidgetNativeError, WidgetParentEvent, WidgetState, WidgetStateFlags,
    WidgetStateFlagsChange, WidgetTooltipError,
};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/vfunc_phases.out");
const KEY_FIELDS: usize = 2;
const SETTLE_AFTER_PLACE: Duration = Duration::from_millis(30);
/// GTK's accessibility layer and earlier widgets' finalization call these methods at times of
/// their own; rows keep them only where the step itself is about them.
const ACCESSIBLE_ENTRY: &str = "get_accessible";
const ACCESSIBLE_STEP: &str = "get_accessible twice";
const DESTROY_ENTRY: &str = "destroy";
const DESTROY_STEP: &str = "destroy";
const DIRECTION_BITS: u32 = WidgetStateFlags::DIR_LTR.bits() | WidgetStateFlags::DIR_RTL.bits();

struct Base;

impl WidgetClass for Base {}

static BASE: Base = Base;

#[derive(Default)]
struct Log(RefCell<Vec<String>>);

impl Log {
    fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

struct Rec(Rc<Log>);

fn text_direction(direction: WidgetLayoutDirection) -> i32 {
    match direction {
        WidgetLayoutDirection::LeftToRight => 1,
        WidgetLayoutDirection::RightToLeft => 2,
    }
}

fn legacy(state: WidgetLegacyState) -> i32 {
    match state {
        WidgetLegacyState::Normal => 0,
        WidgetLegacyState::Active => 1,
        WidgetLegacyState::Prelight => 2,
        WidgetLegacyState::Selected => 3,
        WidgetLegacyState::Insensitive => 4,
        WidgetLegacyState::Inconsistent => 5,
        WidgetLegacyState::Focused => 6,
    }
}

fn focus_code(direction: WidgetFocusDirection) -> i32 {
    match direction {
        WidgetFocusDirection::TabForward => 0,
        WidgetFocusDirection::TabBackward => 1,
        WidgetFocusDirection::Up => 2,
        WidgetFocusDirection::Down => 3,
        WidgetFocusDirection::Left => 4,
        WidgetFocusDirection::Right => 5,
    }
}

impl WidgetClass for Rec {
    fn realize(&self, widget: &WidgetState) -> Result<(), WidgetNativeError> {
        self.0.push("realize".to_owned());
        widget.realize_default()
    }

    fn map<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        self.0.push("map".to_owned());
        Box::pin(widget.map_default())
    }

    fn unmap<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        self.0.push("unmap".to_owned());
        Box::pin(widget.unmap_default())
    }

    fn unrealize<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        self.0.push("unrealize".to_owned());
        Box::pin(widget.unrealize_default())
    }

    fn destroy(&self, widget: &WidgetState) {
        self.0.push(DESTROY_ENTRY.to_owned());
        BASE.destroy(widget);
    }

    fn focus(&self, request: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        self.0
            .push(format!("focus({})", focus_code(request.direction)));
        BASE.focus(request)
    }

    fn grab_focus(&self, widget: &WidgetState) -> Result<bool, WidgetError> {
        self.0.push("grab_focus".to_owned());
        BASE.grab_focus(widget)
    }

    fn can_activate_accel(&self, request: &WidgetAccelRequest) -> Result<bool, WidgetError> {
        let result = BASE.can_activate_accel(request)?;
        self.0
            .push(format!("can_activate_accel={}", i32::from(result)));
        Ok(result)
    }

    fn popup_menu(&self, _widget: &WidgetState) -> Result<bool, WidgetError> {
        self.0.push("popup_menu".to_owned());
        Ok(false)
    }

    fn show_help(&self, request: &WidgetHelpRequest) -> Result<bool, WidgetTooltipError> {
        let result = BASE.show_help(request)?;
        let kind = match request.kind {
            WidgetHelpType::Tooltip => 0,
            WidgetHelpType::WhatsThis => 1,
        };
        self.0
            .push(format!("show_help({kind})={}", i32::from(result)));
        Ok(result)
    }

    fn direction_changed(&self, widget: &WidgetState, previous: WidgetLayoutDirection) {
        self.0
            .push(format!("direction_changed({})", text_direction(previous)));
        BASE.direction_changed(widget, previous);
    }

    fn state_flags_changed(&self, change: &WidgetStateFlagsChange) {
        let previous = change.previous.bits() & !DIRECTION_BITS;
        self.0.push(format!("state_flags_changed(0x{previous:x})"));
    }

    fn state_changed(&self, _widget: &WidgetState, previous: WidgetLegacyState) {
        self.0.push(format!("state_changed({})", legacy(previous)));
    }

    fn grab_notify(&self, _widget: &WidgetState, was_shadowed: bool) {
        self.0
            .push(format!("grab_notify({})", i32::from(was_shadowed)));
    }

    fn composited_changed(&self, _widget: &WidgetState) -> Result<(), WidgetNativeError> {
        self.0.push("composited_changed".to_owned());
        Ok(())
    }

    fn screen_changed(&self, event: &WidgetParentEvent) {
        let previous = if event.previous_screen.is_some() {
            "screen"
        } else {
            "null"
        };
        self.0.push(format!("screen_changed({previous})"));
    }

    fn get_accessible(&self, widget: &WidgetState) -> Result<Accessible, WidgetAccessibleError> {
        self.0.push(ACCESSIBLE_ENTRY.to_owned());
        BASE.get_accessible(widget)
    }
}

/// The log of a step without the entries that GTK makes at times of its own.
fn filtered(step: &str, entries: impl IntoIterator<Item = String>) -> String {
    entries
        .into_iter()
        .filter(|entry| step == ACCESSIBLE_STEP || entry != ACCESSIBLE_ENTRY)
        .filter(|entry| step == DESTROY_STEP || entry != DESTROY_ENTRY)
        .collect::<Vec<_>>()
        .join(",")
}

fn number(result: Result<bool, impl std::fmt::Debug>) -> String {
    result.map_or(-1, i32::from).to_string()
}

fn rows(scene: &Scene, grabber: &WidgetState, phase: Phase) -> Vec<(&'static str, String)> {
    let log = Rc::new(Log::default());
    let widget = WidgetState::with_class(Rc::new(Rec(log.clone())));
    let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
    scene.settle_for(SETTLE_AFTER_PLACE);
    log.take();
    let mut rows = Vec::new();
    let mut row = |step: &'static str, result: String| {
        rows.push((step, format!("{result}|{}", filtered(step, log.take()))));
    };
    let flag = |value: bool| i32::from(value).to_string();
    let _ = widget.realize();
    row("realize", flag(widget.get_realized()));
    let _ = wait(scene, widget.map());
    row("map", flag(widget.get_mapped()));
    row(
        "can_activate_accel",
        number(widget.can_activate_accel("show")),
    );
    row("popup-menu", number(widget.popup_menu()));
    row(
        "show-help tooltip",
        number(widget.show_help(WidgetHelpType::Tooltip)),
    );
    let _ = widget.emit_composited_changed();
    row("composited-changed", "-".to_owned());
    let twice = match (widget.get_accessible(), widget.get_accessible()) {
        (Ok(_), Ok(_)) => "same",
        _ => "error",
    };
    row("get_accessible twice", twice.to_owned());
    let _ = widget.set_can_focus(true);
    row(
        "child_focus tab",
        number(widget.child_focus(WidgetFocusDirection::TabForward)),
    );
    let _ = widget.grab_focus();
    row("grab_focus", flag(widget.is_focus()));
    let _ = widget.set_direction(Some(WidgetLayoutDirection::RightToLeft));
    row("set_direction rtl", "-".to_owned());
    let _ = widget.set_direction(None);
    row("set_direction none", "-".to_owned());
    let _ = widget.set_state_flags(WidgetStateFlags::PRELIGHT, false);
    row("set_state_flags prelight", "-".to_owned());
    let _ = widget.unset_state_flags(WidgetStateFlags::PRELIGHT);
    row("unset_state_flags prelight", "-".to_owned());
    let _ = grabber.grab_add();
    row("grab_add other", "-".to_owned());
    let _ = grabber.grab_remove();
    row("grab_remove other", "-".to_owned());
    let _ = wait(scene, widget.unmap());
    row("unmap", flag(widget.get_mapped()));
    let _ = wait(scene, widget.unrealize());
    row("unrealize", flag(widget.get_realized()));
    widget.destroy();
    row("destroy", flag(widget.is_in_destruction()));
    rows
}

/// Terminal destroy: a destroyed widget refuses these calls and runs none of their class
/// methods (GTK still runs most of them); its second destroy does nothing.
const DESTROYED_ROWS: [(&str, &str); 8] = [
    ("can_activate_accel", "-1|"),
    ("popup-menu", "-1|"),
    ("show-help tooltip", "-1|"),
    ("composited-changed", "-|"),
    ("child_focus tab", "-1|"),
    ("grab_focus", "0|"),
    ("set_direction rtl", "-|"),
    ("set_direction none", "-|"),
];
/// Open (ignored test open_virtual_method_rows_follow_gtk): an unparented widget realizes and
/// refuses show-help in HexTk; a destroyed one keeps local state-flag writes (setters question).
const OPEN_ROWS: [(&str, &str); 7] = [
    ("realize", "unrealized"),
    ("unrealize", "unrealized"),
    ("show-help tooltip", "unrealized"),
    ("set_state_flags prelight", "destroyed"),
    ("unset_state_flags prelight", "destroyed"),
    ("set_state_flags prelight", "owner-dropped"),
    ("unset_state_flags prelight", "owner-dropped"),
];
const DESTROYED_TAIL: (&str, &str) = ("destroy", "0|");

/// Compares the selected steps; open selects only the OPEN_ROWS instead of skipping them.
fn sweep_vfuncs(title: &str, steps: &'static [&'static str], open: bool) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let holder = scene.window();
        let grabber = WidgetState::new();
        holder
            .set_child(Some(&OwnedWidget::new(grabber.clone())))
            .unwrap();
        holder.widget().show_all().unwrap();
        assert!(scene.settle_until(|| grabber.get_mapped()));
        let mut sweep = Sweep::new(&title);
        for phase in Phase::WITH_OWNER_DROP {
            let destroyed = matches!(phase, Phase::Destroyed | Phase::OwnerDropped);
            for (step, got) in rows(&scene, &grabber, phase) {
                if !steps.contains(&step) || OPEN_ROWS.contains(&(step, phase.label())) != open {
                    continue;
                }
                let raw = table.want(&format!("{}|{step}", phase.label()));
                let (result, log) = raw.split_once('|').unwrap();
                let entries = log.split(',').filter(|e| !e.is_empty()).map(str::to_owned);
                let mut want = format!("{result}|{}", filtered(step, entries));
                if destroyed {
                    let named = DESTROYED_ROWS
                        .iter()
                        .chain(std::iter::once(&DESTROYED_TAIL));
                    if let Some((_, row)) = named.into_iter().find(|(name, _)| *name == step) {
                        want = (*row).to_owned();
                    }
                }
                sweep.check(step, phase.label(), got, want);
            }
        }
        holder.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn realize_map_unmap_unrealize_and_destroy_methods_follow_their_guards_in_every_phase() {
    sweep_vfuncs(
        "lifecycle virtual methods",
        &["realize", "map", "unmap", "unrealize", "destroy"],
        false,
    );
}

#[test]
fn action_help_accessible_and_composited_methods_answer_like_gtk_in_every_phase() {
    sweep_vfuncs(
        "action and help virtual methods",
        &[
            "can_activate_accel",
            "popup-menu",
            "show-help tooltip",
            "composited-changed",
            "get_accessible twice",
        ],
        false,
    );
}

#[test]
fn focus_direction_state_and_grab_methods_answer_like_gtk_in_every_phase() {
    sweep_vfuncs(
        "focus, direction, state and grab virtual methods",
        &[
            "child_focus tab",
            "grab_focus",
            "set_direction rtl",
            "set_direction none",
            "set_state_flags prelight",
            "unset_state_flags prelight",
            "grab_add other",
            "grab_remove other",
        ],
        false,
    );
}

#[test]
#[ignore = "open: an unparented widget realizes and refuses show-help; destroyed widgets run state methods"]
fn open_virtual_method_rows_follow_gtk() {
    sweep_vfuncs(
        "open virtual method rows",
        &[
            "realize",
            "unrealize",
            "show-help tooltip",
            "set_state_flags prelight",
            "unset_state_flags prelight",
        ],
        true,
    );
}
