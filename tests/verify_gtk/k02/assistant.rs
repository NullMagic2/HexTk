//! Module: hex_toolkit.tests.verify_gtk.k02.assistant
//! Purpose: Run GtkAssistant's page sequence (insert, remove, navigation, page properties,
//! forward function, commit, action widgets) in every assistant phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: One fixed sequence per phase on an assistant placed before it has pages, as
//! V/probes/gtk-k02/assistant_sweep.c (probes/assistant_sweep.out). GTK takes page indexes and
//! widgets where HexTk takes the page ids returned at insertion, so the test keeps the id of
//! every named page; the "stranger" rows use the id of a removed page, whose typed refusal
//! stands for the default GTK returns after its g_return_val_if_fail. GTK crashes continuing
//! the sequence on a destroyed assistant, so the destroyed rows end where the probe's do.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::place_window;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::assistant::{
    Assistant, AssistantClass, AssistantOptions, AssistantPageId, AssistantPageType,
};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/assistant_sweep.out");
const KEY_FIELDS: usize = 2;
const FAR: i32 = 99;
/// Destroyed-assistant rows under HexTk's terminal-destroy rule: page inserts are refused (so
/// no pages exist to read, remove or select), where GTK still edits the disposed notebook.
const DESTROYED_ROWS: [(&str, &str); 12] = [
    ("append p0", "-1"),
    ("append p1", "-1"),
    ("prepend p2", "-1"),
    ("insert p3 at 99", "-1"),
    ("insert p4 at -1", "-1"),
    ("insert p5 at 1", "-1"),
    ("pages", "[]"),
    ("nth -1", "null"),
    ("remove -1", "[]"),
    ("remove 1", "[]"),
    ("set_current 1", "-1"),
    ("set_current 99", "-1"),
];

/// The default class every assistant uses here.
struct Plain;

impl AssistantClass for Plain {}

fn page(name: &str) -> OwnedWidget {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    widget.show().unwrap();
    OwnedWidget::new(widget)
}

fn type_nick(page_type: AssistantPageType) -> &'static str {
    match page_type {
        AssistantPageType::Intro => "intro",
        AssistantPageType::Content => "content",
        AssistantPageType::Confirm => "confirm",
        AssistantPageType::Summary => "summary",
        AssistantPageType::Progress => "progress",
        AssistantPageType::Custom => "custom",
    }
}

struct Run {
    assistant: Assistant,
    ids: RefCell<Vec<(String, AssistantPageId)>>,
    rows: RefCell<Vec<(String, String)>>,
}

impl Run {
    fn row(&self, step: &str, value: impl ToString) {
        self.rows
            .borrow_mut()
            .push((step.to_owned(), value.to_string()));
    }

    fn name_at(&self, index: i32) -> String {
        self.assistant
            .nth_page(index)
            .map_or("null".to_owned(), |page| {
                page.widget_state().get_name().to_string()
            })
    }

    fn pages(&self) -> String {
        let names: Vec<String> = (0..self.assistant.n_pages() as i32)
            .map(|index| self.name_at(index))
            .collect();
        format!("[{}]", names.join(","))
    }

    /// Inserts a named page and prints its index, or -1 when refused.
    fn insert(
        &self,
        step: &str,
        name: &str,
        insert: impl FnOnce(&OwnedWidget) -> Option<AssistantPageId>,
    ) {
        let widget = page(name);
        let index = match insert(&widget) {
            Some(id) => {
                self.ids.borrow_mut().push((name.to_owned(), id));
                (0..self.assistant.n_pages() as i32)
                    .find(|index| self.name_at(*index) == name)
                    .unwrap_or(-1)
            }
            None => -1,
        };
        self.row(step, index);
    }

    fn id_at(&self, index: i32) -> Option<AssistantPageId> {
        let name = self.name_at(index);
        self.ids
            .borrow()
            .iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, id)| *id)
    }

    fn id_of(&self, name: &str) -> AssistantPageId {
        self.ids
            .borrow()
            .iter()
            .find(|(candidate, _)| candidate == name)
            .map(|(_, id)| *id)
            .expect("the page was inserted")
    }
}

fn sequence(run: &Run, phase: Phase) {
    let a = &run.assistant;
    run.row("n_pages empty", a.n_pages());
    run.row("current empty", a.current_page());
    run.row("nth empty", run.name_at(0));
    run.insert("append p0", "p0", |p| a.append_page(p).ok());
    run.insert("append p1", "p1", |p| a.append_page(p).ok());
    run.insert("prepend p2", "p2", |p| a.prepend_page(p).ok());
    run.insert("insert p3 at 99", "p3", |p| a.insert_page(p, FAR).ok());
    run.insert("insert p4 at -1", "p4", |p| a.insert_page(p, -1).ok());
    run.insert("insert p5 at 1", "p5", |p| a.insert_page(p, 1).ok());
    run.row("pages", run.pages());
    run.row("current", a.current_page());
    run.row("nth -1", run.name_at(-1));
    run.row("nth 99", run.name_at(FAR));
    let last = a.n_pages() as i32 - 1;
    if let Some(id) = run.id_at(last) {
        let _ = a.remove_page(id);
    }
    run.row("remove -1", run.pages());
    if let Some(id) = run.id_at(1) {
        let _ = a.remove_page(id);
    }
    run.row("remove 1", run.pages());
    let _ = a.set_current_page(1);
    run.row("set_current 1", a.current_page());
    let _ = a.set_current_page(FAR);
    run.row("set_current 99", a.current_page());
    if phase == Phase::Destroyed {
        return;
    }
    let _ = a.set_current_page(0);
    let _ = a.next_page();
    run.row("next_page", a.current_page());
    let _ = a.previous_page();
    run.row("previous_page", a.current_page());
    let _ = a.previous_page();
    run.row("previous_page at first", a.current_page());
    let first = run.id_at(0).expect("the first page has an id");
    let flag = |value: Result<bool, _>| i32::from(value.unwrap_or(false));
    let title = |id| {
        a.page_title(id)
            .ok()
            .flatten()
            .unwrap_or_else(|| "null".to_owned())
    };
    run.row("title default", title(first));
    let _ = a.set_page_title(first, Some("T"));
    run.row("title set", title(first));
    run.row("complete default", flag(a.page_complete(first)));
    let _ = a.set_page_complete(first, true);
    run.row("complete set", flag(a.page_complete(first)));
    let kind = |id| type_nick(a.page_type(id).unwrap_or(AssistantPageType::Content));
    run.row("type default", kind(first));
    let _ = a.set_page_type(first, AssistantPageType::Confirm);
    run.row("type set", kind(first));
    run.row("padding default", flag(a.page_has_padding(first)));
    let _ = a.set_page_has_padding(first, false);
    run.row("padding set", flag(a.page_has_padding(first)));
    let image = |present: bool| if present { "pixbuf" } else { "null" };
    let header = a.page_header_image(first).ok().flatten().is_some();
    run.row("header image default", image(header));
    let side = a.page_side_image(first).ok().flatten().is_some();
    run.row("side image default", image(side));
    let stranger = run.id_of("p4");
    let _ = a.set_page_title(stranger, Some("X"));
    let _ = a.set_page_complete(stranger, true);
    run.row("stranger title", title(stranger));
    run.row("stranger complete", flag(a.page_complete(stranger)));
    run.row("stranger type", kind(stranger));
    let padding = a.page_has_padding(stranger).unwrap_or(true);
    run.row("stranger padding", i32::from(padding));
    let _ = a.set_page_type(first, AssistantPageType::Content);
    let _ = a.set_current_page(0);
    let _ = a.set_forward_page_func(Some(Rc::new(|_, current| current + 2)));
    let _ = a.next_page();
    run.row("forward func next", a.current_page());
    let _ = a.set_forward_page_func(None);
    let _ = a.commit();
    let _ = a.previous_page();
    run.row("previous after commit", a.current_page());
    let action = page("x");
    let _ = a.add_action_widget(&action);
    let parented = |widget: &OwnedWidget| {
        if widget.widget_state().has_container_parent() {
            "parented"
        } else {
            "null"
        }
    };
    run.row("add_action_widget", parented(&action));
    let _ = a.remove_action_widget(&action);
    run.row("remove_action_widget", parented(&action));
}

/// Runs the whole sequence in every phase and checks the steps whose name starts with one of
/// the prefixes (the sequence's state depends on every earlier step).
fn sweep_steps(title: &'static str, prefixes: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = scene.runtime().window_environment();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            let assistant = Assistant::with_environment(
                AssistantOptions::default(),
                Rc::new(Plain),
                Some(&environment),
                None,
            )
            .expect("the assistant builds");
            assistant.window().set_default_size(100, 80).unwrap();
            place_window(&scene, &assistant.window(), phase);
            let run = Run {
                assistant,
                ids: RefCell::default(),
                rows: RefCell::default(),
            };
            sequence(&run, phase);
            for (step, got) in run.rows.take() {
                if !prefixes.iter().any(|prefix| step.starts_with(prefix)) {
                    continue;
                }
                let mut want = table.want(&format!("{}|{step}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(name, _)| *name == step) {
                        want = row;
                    }
                }
                sweep.check(&step, phase.label(), got.as_str(), want);
            }
            run.assistant.window().widget().destroy();
        }
        sweep.finish();
    });
}

#[test]
fn assistant_pages_insert_and_remove_like_gtk_in_every_phase() {
    sweep_steps(
        "assistant pages",
        &[
            "n_pages", "current", "nth", "append", "prepend", "insert", "pages", "remove",
        ],
    );
}

#[test]
fn assistant_navigation_follows_gtk_in_every_phase() {
    sweep_steps(
        "assistant navigation",
        &["set_current", "next_page", "previous", "forward func"],
    );
}

#[test]
fn assistant_page_properties_round_trip_like_gtk() {
    sweep_steps(
        "assistant page properties",
        &[
            "title",
            "complete",
            "type",
            "padding",
            "header image",
            "side image",
        ],
    );
}

#[test]
fn assistant_page_calls_on_a_removed_page_answer_gtk_defaults() {
    sweep_steps("assistant stranger page", &["stranger"]);
}

#[test]
fn assistant_action_widgets_are_packed_and_removed_like_gtk() {
    sweep_steps(
        "assistant action widgets",
        &["add_action_widget", "remove_action_widget"],
    );
}
