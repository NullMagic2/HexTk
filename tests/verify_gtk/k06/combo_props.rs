//! Module: hex_toolkit.tests.verify_gtk.k06.combo_props
//! Purpose: Sweep the GtkComboBox members (model, active, active id, id and entry text columns,
//! frame, focus on click, button sensitivity, wrap width, span columns, popup fixed width,
//! tearoffs, title, has-entry, popup-shown, cell area) through every phase of the combo,
//! against GTK 3.24, with HexTk's terminal destroy rows named.
//! Created: 2026-11-23
//! Architecture: probes/combo_props.out (V/probes/gtk-k06/combo_props.c): each row places a
//! fresh combo over a (text, id, span) list a/b/c with a text cell, reads the default, sets a
//! sample twice and records the read-back value, the widget notifies and changed emissions.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::CellRendererText;
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::combo_box::{ComboBox, ComboButtonSensitivity};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/combo_props.out");
const KEY_FIELDS: usize = 2;
const ROWS: [&str; 3] = ["a", "b", "c"];
const SPAN: i32 = 1;
/// Members whose write HexTk refuses on a destroyed combo (terminal destroy: the last state
/// stays and nothing notifies); GTK writes them into the disposed combo.
const DESTROYED_REFUSED: [&str; 11] = [
    "model",
    "id-column",
    "entry-text-column",
    "has-frame",
    "focus-on-click",
    "button-sensitivity",
    "wrap-width",
    "popup-fixed-width",
    "add-tearoffs",
    "tearoff-title",
    "active-id",
];

/// The probes' (text, id, span) list a, b, c.
pub fn combo_store() -> ColumnListStore {
    let store =
        ColumnListStore::new(&[ColumnType::String, ColumnType::String, ColumnType::I32]).unwrap();
    for name in ROWS {
        let text = || ColumnValue::String(Some(name.to_owned()));
        store
            .insert_with_values(-1, &[(0, text()), (1, text()), (2, ColumnValue::I32(SPAN))])
            .unwrap();
    }
    store
}

/// A combo over the list with a text cell showing column 0, as the probe builds it.
pub fn text_combo(model: &ColumnModel) -> ComboBox {
    let combo = ComboBox::new_with_model(model.clone()).unwrap();
    let cell = CellRendererText::new().renderer();
    combo.cell_layout().pack_start(&cell, true).unwrap();
    combo.cell_layout().add_attribute(&cell, "text", 0).unwrap();
    combo
}

fn column(value: Option<usize>) -> String {
    value.map_or("-1".to_owned(), |value| value.to_string())
}

fn flag(value: bool) -> String {
    value.to_string()
}

struct Ctx {
    combo: ComboBox,
    other: ColumnModel,
}

type Get = fn(&Ctx) -> String;
type Set = fn(&Ctx);

struct Member {
    name: &'static str,
    get: Get,
    set: Option<Set>,
    prepare: Option<Set>,
}

fn members() -> Vec<Member> {
    let member = |name, get: Get, set: Option<Set>| Member {
        name,
        get,
        set,
        prepare: None,
    };
    vec![
        member(
            "model",
            |c| match c.combo.get_model() {
                None => "null".to_owned(),
                Some(model) if model.same_model(&c.other) => "other".to_owned(),
                Some(_) => "first".to_owned(),
            },
            Some(|c| {
                let _ = c.combo.set_model(Some(c.other.clone()));
            }),
        ),
        member(
            "active",
            |c| {
                c.combo
                    .get_active()
                    .ok()
                    .flatten()
                    .map_or("-1".to_owned(), |i| i.to_string())
            },
            Some(|c| {
                let _ = c.combo.set_active(Some(1));
            }),
        ),
        Member {
            name: "active-id",
            get: |c| {
                c.combo
                    .get_active_id()
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| "null".to_owned())
            },
            set: Some(|c| {
                let _ = c.combo.set_active_id(Some("b"));
            }),
            prepare: Some(|c| {
                let _ = c.combo.set_id_column(Some(1));
            }),
        },
        member(
            "id-column",
            |c| column(c.combo.get_id_column()),
            Some(|c| {
                let _ = c.combo.set_id_column(Some(1));
            }),
        ),
        member(
            "entry-text-column",
            |c| column(c.combo.get_entry_text_column()),
            Some(|c| {
                let _ = c.combo.set_entry_text_column(Some(0));
            }),
        ),
        member(
            "has-frame",
            |c| flag(c.combo.get_has_frame()),
            Some(|c| {
                let _ = c.combo.set_has_frame(false);
            }),
        ),
        member(
            "focus-on-click",
            |c| flag(c.combo.get_focus_on_click()),
            Some(|c| {
                let _ = c.combo.set_focus_on_click(false);
            }),
        ),
        member(
            "button-sensitivity",
            |c| {
                match c.combo.get_button_sensitivity() {
                    ComboButtonSensitivity::Auto => 0,
                    ComboButtonSensitivity::On => 1,
                    ComboButtonSensitivity::Off => 2,
                }
                .to_string()
            },
            Some(|c| {
                let _ = c.combo.set_button_sensitivity(ComboButtonSensitivity::Off);
            }),
        ),
        member(
            "wrap-width",
            |c| c.combo.get_wrap_width().to_string(),
            Some(|c| {
                let _ = c.combo.set_wrap_width(2);
            }),
        ),
        member(
            "row-span-column",
            |c| column(c.combo.get_row_span_column()),
            Some(|c| {
                let _ = c.combo.set_row_span_column(Some(2));
            }),
        ),
        member(
            "column-span-column",
            |c| column(c.combo.get_column_span_column()),
            Some(|c| {
                let _ = c.combo.set_column_span_column(Some(2));
            }),
        ),
        member(
            "popup-fixed-width",
            |c| flag(c.combo.get_popup_fixed_width()),
            Some(|c| {
                let _ = c.combo.set_popup_fixed_width(false);
            }),
        ),
        member(
            "add-tearoffs",
            |c| flag(c.combo.get_add_tearoffs()),
            Some(|c| {
                let _ = c.combo.set_add_tearoffs(true);
            }),
        ),
        member(
            "tearoff-title",
            |c| c.combo.get_title().unwrap_or_else(|| "null".to_owned()),
            Some(|c| {
                let _ = c.combo.set_title(Some("T"));
            }),
        ),
        member("has-entry", |c| flag(c.combo.get_has_entry()), None),
        member("popup-shown", |c| flag(c.combo.get_popup_shown()), None),
        member(
            "cell-area",
            |c| {
                if c.combo.cell_area().is_some() {
                    "object"
                } else {
                    "null"
                }
                .to_owned()
            },
            None,
        ),
    ]
}

/// GTK's row, or the terminal destroy row: a refused write keeps the destroyed default.
fn expected(table: &ProbeTable, phase: Phase, name: &str) -> String {
    let gtk = table.want(&format!("{}|{name}", phase.label())).to_owned();
    if phase != Phase::Destroyed || !DESTROYED_REFUSED.contains(&name) {
        return gtk;
    }
    let default = gtk.split('|').next().unwrap().to_owned();
    format!("{default}|{default}|[]|{default}|[]")
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for member in members().into_iter().filter(|m| names.contains(&m.name)) {
                let store = combo_store();
                let ctx = Ctx {
                    combo: text_combo(store.model()),
                    other: combo_store().model().clone(),
                };
                if let Some(prepare) = member.prepare {
                    prepare(&ctx);
                }
                let _placed = scene.place(&OwnedWidget::new(ctx.combo.clone()), phase);
                scene.settle_for(std::time::Duration::from_millis(20));
                let notes = Notes::watch(&ctx.combo.widget());
                let changed = Rc::new(RefCell::new(0));
                let sink = changed.clone();
                ctx.combo.connect_changed(move |_| *sink.borrow_mut() += 1);
                let take = || {
                    let names = notes.take();
                    let count = std::mem::take(&mut *changed.borrow_mut());
                    let mut list: Vec<String> = vec!["changed".to_owned(); count];
                    let inner = names.trim_start_matches('[').trim_end_matches(']');
                    list.extend(
                        inner
                            .split(',')
                            .filter(|n| !n.is_empty())
                            .map(str::to_owned),
                    );
                    format!("[{}]", list.join(","))
                };
                let default = (member.get)(&ctx);
                let got = match member.set {
                    None => default,
                    Some(set) => {
                        take();
                        set(&ctx);
                        let after = (member.get)(&ctx);
                        let first = take();
                        set(&ctx);
                        let same = (member.get)(&ctx);
                        format!("{default}|{after}|{first}|{same}|{}", take())
                    }
                };
                let want = expected(&table, phase, member.name);
                sweep.check(member.name, phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn combo_box_model_and_active_members_follow_gtk_in_every_phase() {
    sweep_members("combo model and active", &["model", "active", "active-id"]);
}

#[test]
fn combo_box_column_members_follow_gtk_in_every_phase() {
    sweep_members(
        "combo columns",
        &[
            "id-column",
            "entry-text-column",
            "row-span-column",
            "column-span-column",
        ],
    );
}

#[test]
fn combo_box_appearance_members_follow_gtk_in_every_phase() {
    sweep_members(
        "combo appearance",
        &[
            "has-frame",
            "focus-on-click",
            "button-sensitivity",
            "has-entry",
            "cell-area",
        ],
    );
}

#[test]
fn combo_box_popup_members_follow_gtk_in_every_phase() {
    sweep_members(
        "combo popup",
        &[
            "wrap-width",
            "popup-fixed-width",
            "add-tearoffs",
            "tearoff-title",
            "popup-shown",
        ],
    );
}
