//! Module: hex_toolkit.tests.verify_gtk.r02.dialog_bounds
//! Purpose: Sweep GtkDialog and GtkInfoBar members with boundary inputs (unknown and special
//! response ids, empty labels, Help and header-bar packing, odd action widgets, duplicate
//! responses, empty lists, close without cancel) on unrealized and mapped objects vs GTK 3.24.
//! Created: 2026-11-26
//! Architecture: Each row builds a fresh dialog (or a bar in a scene toplevel), runs one case
//! and prints the result and notify names as V/probes/gtk2-r02/dialog_bounds.c prints GTK's
//! (probes/dialog_bounds.out). GTK aborts on a parented action widget, so that row is HexTk's
//! refusal (PARENTED); the C flags constructor's MODAL|DESTROY_WITH_PARENT are window setters.

use crate::fixture::{on_scenario_stack, same_widget};
use crate::gtk_r02_support::flag;
use crate::sweep::{Notes, ProbeTable, Scene, Sweep};
use hex_toolkit::dialog::{DialogWindow, ResponseId};
use hex_toolkit::info_bar::{InfoBar, InfoBarMessageType};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/dialog_bounds.out");
const KEY_FIELDS: usize = 2;
const CLOSE_SETTLE: Duration = Duration::from_millis(30);
const UNKNOWN: ResponseId = ResponseId::new(12345);
const MISSING: ResponseId = ResponseId::new(99);
const A: ResponseId = ResponseId::new(1);
const W: ResponseId = ResponseId::new(3);
/// GTK aborts (g_assert in apply_response_for_action_area) when a parented widget becomes a
/// dialog action widget; HexTk refuses it and leaves it in its parent.
const PARENTED: &str = "0 box -1";
/// Open row (ignored test): GTK hides a header-bar dialog's action_box and leaves its action
/// area visible; HexTk has no action_box and hides the action area itself (dialog.rs).
const OPEN_ROWS: [&str; 1] = ["dialog new header"];

#[derive(Clone, Copy, PartialEq)]
enum State {
    Unrealized,
    Mapped,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            State::Unrealized => "unrealized",
            State::Mapped => "mapped",
        }
    }
}

struct Ctx<'a> {
    scene: &'a Scene,
    state: State,
    responses: Rc<Cell<i32>>,
    last: Rc<Cell<i32>>,
    notes: Option<Notes>,
    /// Dialog handles stay alive until the row is read: dropping the last DialogWindow handle
    /// destroys its window (HexTk owner drop).
    keep: Vec<DialogWindow>,
}

impl Ctx<'_> {
    fn dialog(&mut self, header: bool) -> DialogWindow {
        let environment = self.scene.runtime().window_environment();
        let dialog = DialogWindow::with_environment(None, header, &environment).unwrap();
        dialog.window().set_default_size(100, 80).unwrap();
        let (count, last) = (self.responses.clone(), self.last.clone());
        dialog.connect_response(move |(_, response)| {
            count.set(count.get() + 1);
            last.set(response.value());
        });
        self.show(&dialog.window());
        self.keep.push(dialog.clone());
        dialog
    }

    fn show(&self, window: &hex_toolkit::window::Window) {
        if self.state == State::Mapped {
            window.widget().show().unwrap();
            let widget = window.widget();
            assert!(self.scene.settle_until(|| widget.get_mapped()));
            self.scene.settle_for(Duration::from_millis(20));
        }
    }

    fn watch(&mut self, widget: &hex_toolkit::widget::WidgetState) {
        self.notes = Some(Notes::watch(widget));
    }

    fn bar(&mut self) -> InfoBar {
        let bar = InfoBar::new().unwrap();
        let (count, last) = (self.responses.clone(), self.last.clone());
        bar.connect_response(move |event| {
            count.set(count.get() + 1);
            last.set(event.response.value());
        });
        let window = self.scene.window();
        window
            .set_child(Some(&OwnedWidget::new(bar.clone())))
            .unwrap();
        bar.widget().show().unwrap();
        self.show(&window);
        bar
    }

    fn emitted(&self) -> String {
        format!("{} {}", self.responses.get(), self.last.get())
    }
}

fn children(area: &WidgetBox) -> usize {
    area.snapshot().children.len()
}

/// gtk_container_get_children of the header bar: the packed children, not its internal
/// title and decoration boxes.
fn header_children(dialog: &DialogWindow) -> i32 {
    dialog.get_header_bar().map_or(-1, |bar| {
        OwnedWidget::new(bar)
            .children()
            .map_or(-2, |children| children.len() as i32)
    })
}

fn response_of(dialog: &DialogWindow, widget: &hex_toolkit::widget::WidgetState) -> i32 {
    dialog
        .get_response_for_widget(widget)
        .unwrap_or(ResponseId::NONE)
        .value()
}

fn first_response(dialog: &DialogWindow) -> String {
    let first = dialog
        .get_action_area()
        .snapshot()
        .children
        .first()
        .cloned();
    first.map_or("none".to_owned(), |child| {
        response_of(dialog, &child.widget).to_string()
    })
}

type Run = fn(&mut Ctx) -> String;

fn dialog_cases() -> Vec<(&'static str, Run)> {
    vec![
        ("dialog new", |c| {
            let d = c.dialog(false);
            c.watch(&d.window().widget());
            format!(
                "{} {} {}",
                children(&d.get_action_area()),
                if d.get_header_bar().is_some() {
                    "bar"
                } else {
                    "null"
                },
                d.get_action_area().widget().is_visible()
            )
        }),
        ("dialog new header", |c| {
            let d = c.dialog(true);
            c.watch(&d.window().widget());
            format!(
                "{} {} {} {}",
                children(&d.get_action_area()),
                if d.get_header_bar().is_some() {
                    "bar"
                } else {
                    "null"
                },
                d.get_action_area().widget().is_visible(),
                header_children(&d)
            )
        }),
        ("dialog new_with_buttons flags", |c| {
            let d = if c.state == State::Unrealized {
                let d = DialogWindow::new_with_buttons(None, false, &[]).unwrap();
                c.keep.push(d.clone());
                d
            } else {
                c.dialog(false)
            };
            let window = d.window();
            let _ = window.set_modal(true);
            window.set_destroy_with_parent(true);
            c.show(&window);
            format!(
                "{} {} {} {}",
                children(&d.get_action_area()),
                window.get_modal(),
                window.destroy_with_parent(),
                if window.title().is_some() {
                    "title"
                } else {
                    "null"
                }
            )
        }),
        ("dialog new_with_buttons header", |c| {
            let buttons = [("_OK", ResponseId::OK), ("_Cancel", ResponseId::CANCEL)];
            let d = if c.state == State::Unrealized {
                let d = DialogWindow::new_with_buttons(Some("t"), true, &buttons).unwrap();
                c.keep.push(d.clone());
                d
            } else {
                let d = c.dialog(true);
                d.add_buttons(&buttons).unwrap();
                d
            };
            format!("{} {}", children(&d.get_action_area()), header_children(&d))
        }),
        ("dialog add_button empty", |c| {
            let d = c.dialog(false);
            c.watch(&d.window().widget());
            let button = d.add_button("", A).ok();
            let label = button.as_ref().map(|b| b.label()).unwrap_or_default();
            let id = button.map_or(-99, |b| response_of(&d, b.widget()));
            format!("{} [{label}] {id}", children(&d.get_action_area()))
        }),
        ("dialog add_button help", |c| {
            let d = c.dialog(false);
            c.watch(&d.window().widget());
            let button = d.add_button("_Help", ResponseId::HELP).unwrap();
            let boxed = d.get_action_button_box();
            let secondary = d
                .get_action_area()
                .snapshot()
                .children
                .iter()
                .find(|child| same_widget(&child.widget, button.widget()))
                .is_some_and(|child| boxed.get_child_secondary(child.id).unwrap_or(false));
            format!("{} {secondary}", children(&d.get_action_area()))
        }),
        ("dialog add_button header", |c| {
            let d = c.dialog(true);
            c.watch(&d.window().widget());
            let _ = d.add_button("_OK", ResponseId::OK);
            let _ = d.add_button("_Cancel", ResponseId::CANCEL);
            format!("{} {}", children(&d.get_action_area()), header_children(&d))
        }),
        ("dialog add_buttons none", |c| {
            let d = c.dialog(false);
            c.watch(&d.window().widget());
            let _ = d.add_buttons(&[]);
            children(&d.get_action_area()).to_string()
        }),
        ("dialog add_action_widget label", |c| {
            let d = c.dialog(false);
            c.watch(&d.window().widget());
            let label = Label::new("l");
            let _ = d.add_action_widget(OwnedWidget::new(label.clone()), W);
            format!(
                "{} {}",
                children(&d.get_action_area()),
                response_of(&d, label.widget())
            )
        }),
        ("dialog response unknown", |c| {
            let d = c.dialog(false);
            c.watch(&d.window().widget());
            let _ = d.response(UNKNOWN);
            c.emitted()
        }),
        ("dialog response none", |c| {
            let d = c.dialog(false);
            c.watch(&d.window().widget());
            let _ = d.response(ResponseId::NONE);
            c.emitted()
        }),
        ("dialog set_default_response missing", |c| {
            let d = c.dialog(false);
            let _ = d.add_button("A", A);
            c.watch(&d.window().widget());
            let _ = d.set_default_response(MISSING);
            if d.window().get_default_widget().is_some() {
                "widget"
            } else {
                "null"
            }
            .to_owned()
        }),
        ("dialog set_default_response header", |c| {
            let d = c.dialog(true);
            let ok = d.add_button("_OK", ResponseId::OK).unwrap();
            c.watch(&d.window().widget());
            let _ = d.set_default_response(ResponseId::OK);
            match d.window().get_default_widget().map(|w| w.widget_state()) {
                Some(w) if same_widget(&w, ok.widget()) => "ok",
                Some(_) => "other",
                None => "null",
            }
            .to_owned()
        }),
        ("dialog set_response_sensitive missing", |c| {
            let d = c.dialog(false);
            let a = d.add_button("A", A).unwrap();
            c.watch(&d.window().widget());
            let _ = d.set_response_sensitive(MISSING, false);
            flag(a.widget().is_sensitive())
        }),
        ("dialog set_response_sensitive twice", |c| {
            let d = c.dialog(false);
            let a = d.add_button("A", A).unwrap();
            let a2 = d.add_button("A2", A).unwrap();
            c.watch(&d.window().widget());
            let _ = d.set_response_sensitive(A, false);
            let first = d
                .get_widget_for_response(A)
                .is_some_and(|w| same_widget(&w.widget_state(), a.widget()));
            format!(
                "{} {} {}",
                a.widget().is_sensitive(),
                a2.widget().is_sensitive(),
                if first { 0 } else { 1 }
            )
        }),
        ("dialog set_alternative_button_order missing", |c| {
            let d = c.dialog(false);
            let _ = d.add_buttons(&[("A", A), ("B", ResponseId::new(2))]);
            c.watch(&d.window().widget());
            let _ =
                d.set_alternative_button_order(&[MISSING, ResponseId::new(98), ResponseId::NONE]);
            first_response(&d)
        }),
        (
            "dialog set_alternative_button_order_from_array empty",
            |c| {
                let d = c.dialog(false);
                let _ = d.add_buttons(&[("A", A), ("B", ResponseId::new(2))]);
                c.watch(&d.window().widget());
                let _ = d.set_alternative_button_order_from_array(&[]);
                first_response(&d)
            },
        ),
        ("dialog close header", |c| {
            let d = c.dialog(true);
            c.watch(&d.window().widget());
            let _ = d.close();
            c.scene.settle_for(CLOSE_SETTLE);
            c.emitted()
        }),
        ("dialog destroyed action widget", |c| {
            let d = c.dialog(false);
            let a = d.add_button("A", A).unwrap();
            c.watch(&d.window().widget());
            a.widget().destroy();
            let widget = if d.get_widget_for_response(A).is_some() {
                "widget"
            } else {
                "null"
            };
            format!("{} {widget}", children(&d.get_action_area()))
        }),
    ]
}

fn bar_actions(bar: &InfoBar) -> usize {
    children(&bar.get_action_area())
}

fn message_nick(kind: InfoBarMessageType) -> &'static str {
    match kind {
        InfoBarMessageType::Info => "info",
        InfoBarMessageType::Warning => "warning",
        InfoBarMessageType::Question => "question",
        InfoBarMessageType::Error => "error",
        InfoBarMessageType::Other => "other",
    }
}

fn bar_cases() -> Vec<(&'static str, Run)> {
    vec![
        ("info_bar new_with_buttons none", |_| {
            let bar = InfoBar::new_with_buttons(&[]).unwrap();
            bar_actions(&bar).to_string()
        }),
        ("info_bar add_action_widget parented", |c| {
            let bar = c.bar();
            c.watch(&bar.widget());
            let holder = WidgetBox::new(hex_toolkit::box_layout::BoxOrientation::Horizontal, 0);
            let button = Button::new("p");
            holder
                .pack_start(OwnedWidget::new(button.clone()), false, false, 0)
                .unwrap();
            let _ = bar.add_action_widget(OwnedWidget::new(button.clone()), W);
            let parent = button.widget().container_parent();
            let inside = parent.is_some_and(|p| same_widget(&p, &holder.widget()));
            format!(
                "{} {}",
                bar_actions(&bar),
                if inside { "box" } else { "other" }
            )
        }),
        ("info_bar add_buttons none", |c| {
            let bar = c.bar();
            c.watch(&bar.widget());
            let _ = bar.add_buttons(&[]);
            bar_actions(&bar).to_string()
        }),
        ("info_bar response unknown", |c| {
            let bar = c.bar();
            c.watch(&bar.widget());
            let _ = bar.response(UNKNOWN);
            c.emitted()
        }),
        ("info_bar set_default_response missing", |c| {
            let bar = c.bar();
            let (_, a) = bar.add_button("A", A).unwrap();
            c.watch(&bar.widget());
            let _ = bar.set_default_response(MISSING);
            flag(a.widget().has_default())
        }),
        ("info_bar set_response_sensitive missing", |c| {
            let bar = c.bar();
            let (_, a) = bar.add_button("A", A).unwrap();
            c.watch(&bar.widget());
            let _ = bar.set_response_sensitive(MISSING, false);
            flag(a.widget().is_sensitive())
        }),
        ("info_bar set_message_type same", |c| {
            let bar = c.bar();
            c.watch(&bar.widget());
            let _ = bar.set_message_type(InfoBarMessageType::Info);
            message_nick(bar.get_message_type()).to_owned()
        }),
        ("info_bar set_message_type other", |c| {
            let bar = c.bar();
            c.watch(&bar.widget());
            let _ = bar.set_message_type(InfoBarMessageType::Other);
            message_nick(bar.get_message_type()).to_owned()
        }),
        ("info_bar set_revealed twice", |c| {
            let bar = c.bar();
            c.watch(&bar.widget());
            let _ = bar.set_revealed(false);
            let _ = bar.set_revealed(false);
            flag(bar.get_revealed())
        }),
        ("info_bar set_revealed hidden", |c| {
            let bar = c.bar();
            bar.widget().hide().unwrap();
            c.watch(&bar.widget());
            let _ = bar.set_revealed(false);
            flag(bar.get_revealed())
        }),
        ("info_bar set_show_close_button twice", |c| {
            let bar = c.bar();
            c.watch(&bar.widget());
            let _ = bar.set_show_close_button(true);
            let _ = bar.set_show_close_button(true);
            format!("{} {}", bar.get_show_close_button(), bar_actions(&bar))
        }),
        ("info_bar close no cancel", |c| {
            let bar = c.bar();
            c.watch(&bar.widget());
            let _ = bar.close();
            c.emitted()
        }),
        ("info_bar close hidden cancel", |c| {
            let bar = c.bar();
            let (_, cancel) = bar.add_button("C", ResponseId::CANCEL).unwrap();
            cancel.widget().hide().unwrap();
            c.watch(&bar.widget());
            let _ = bar.close();
            c.emitted()
        }),
        ("info_bar close insensitive cancel", |c| {
            let bar = c.bar();
            let _ = bar.add_button("C", ResponseId::CANCEL).unwrap();
            let _ = bar.set_response_sensitive(ResponseId::CANCEL, false);
            c.watch(&bar.widget());
            let _ = bar.close();
            c.emitted()
        }),
        ("info_bar close with close button", |c| {
            let bar = c.bar();
            let _ = bar.set_show_close_button(true);
            c.watch(&bar.widget());
            let _ = bar.close();
            c.emitted()
        }),
    ]
}

fn sweep_cases(
    title: &'static str,
    cases: fn() -> Vec<(&'static str, Run)>,
    names: &'static [&'static str],
) {
    sweep_cases_open(title, cases, names, false);
}

fn sweep_cases_open(
    title: &'static str,
    cases: fn() -> Vec<(&'static str, Run)>,
    names: &'static [&'static str],
    open: bool,
) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for state in [State::Unrealized, State::Mapped] {
            for (name, run) in cases() {
                if OPEN_ROWS.contains(&name) != open
                    || !names.iter().any(|prefix| name.starts_with(prefix))
                {
                    continue;
                }
                let mut ctx = Ctx {
                    scene: &scene,
                    state,
                    responses: Rc::new(Cell::new(0)),
                    last: Rc::new(Cell::new(0)),
                    notes: None,
                    keep: Vec::new(),
                };
                let value = run(&mut ctx);
                let notes = ctx.notes.as_ref().map_or("[]".to_owned(), Notes::take);
                let got = format!("{value}|{notes}");
                let want = table.want(&format!("{}|{name}", state.label()));
                sweep.check(name, state.label(), got.as_str(), want);
                drop(ctx);
            }
            for window in scene.runtime().window_environment().list_toplevels() {
                window.widget().destroy();
            }
        }
        sweep.finish();
    });
}

#[test]
fn dialog_constructors_and_button_packing_guard_empty_labels_help_and_header_bars_like_gtk() {
    sweep_cases(
        "dialog constructors and packing",
        dialog_cases,
        &[
            "dialog new",
            "dialog add_button",
            "dialog add_buttons",
            "dialog add_action_widget",
        ],
    );
}

#[test]
fn dialog_responses_defaults_and_sensitivity_guard_unknown_and_duplicate_ids_like_gtk() {
    sweep_cases(
        "dialog responses, defaults and sensitivity",
        dialog_cases,
        &[
            "dialog response",
            "dialog set_default_response",
            "dialog set_response_sensitive",
        ],
    );
}

#[test]
fn dialog_button_order_close_and_destroyed_action_widgets_follow_gtk() {
    sweep_cases(
        "dialog button order, close and destroyed actions",
        dialog_cases,
        &[
            "dialog set_alternative_button_order",
            "dialog close",
            "dialog destroyed action widget",
        ],
    );
}

#[test]
fn info_bar_construction_packing_and_responses_guard_strangers_and_unknown_ids_like_gtk() {
    sweep_cases(
        "info bar packing and responses",
        bar_cases,
        &[
            "info_bar new_with_buttons",
            "info_bar add_",
            "info_bar response",
            "info_bar set_default_response",
            "info_bar set_response_sensitive",
        ],
    );
}

#[test]
fn info_bar_type_reveal_close_button_and_close_signal_follow_gtk() {
    sweep_cases(
        "info bar state and close",
        bar_cases,
        &[
            "info_bar set_message_type",
            "info_bar set_revealed",
            "info_bar set_show_close_button",
            "info_bar close",
        ],
    );
}

#[test]
fn dialog_refuses_a_parented_action_widget_where_gtk_aborts() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let mut sweep = Sweep::new("dialog parented action widget");
        for state in [State::Unrealized, State::Mapped] {
            let mut ctx = Ctx {
                scene: &scene,
                state,
                responses: Rc::new(Cell::new(0)),
                last: Rc::new(Cell::new(0)),
                notes: None,
                keep: Vec::new(),
            };
            let d = ctx.dialog(false);
            let holder = WidgetBox::new(hex_toolkit::box_layout::BoxOrientation::Horizontal, 0);
            let button = Button::new("p");
            holder
                .pack_start(OwnedWidget::new(button.clone()), false, false, 0)
                .unwrap();
            let refused = d
                .add_action_widget(OwnedWidget::new(button.clone()), W)
                .is_err();
            let inside = button
                .widget()
                .container_parent()
                .is_some_and(|p| same_widget(&p, &holder.widget()));
            let got = format!(
                "{} {} {}",
                children(&d.get_action_area()),
                if inside { "box" } else { "other" },
                response_of(&d, button.widget())
            );
            sweep.check("add_action_widget parented", state.label(), refused, true);
            sweep.check(
                "add_action_widget parented",
                state.label(),
                got.as_str(),
                PARENTED,
            );
            d.window().widget().destroy();
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "open: a header-bar dialog hides its action area in HexTk; GTK hides the action_box around it and the action area stays visible (dialog.rs has no action_box)"]
fn header_bar_dialog_keeps_its_action_area_visible_inside_a_hidden_box_like_gtk() {
    sweep_cases_open(
        "header-bar dialog action area",
        dialog_cases,
        &["dialog new"],
        true,
    );
}
