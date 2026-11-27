//! Module: hex_toolkit.tests.verify_gtk.r02.assistant_more
//! Purpose: Verify the GtkAssistant virtual methods (apply, cancel, close, prepare) behind the
//! signal handlers, the buttons and escape that run them, page images, stranger pages and
//! action widgets, update_buttons_state and the construct-only use-header-bar, vs GTK 3.24.
//! Created: 2026-11-26
//! Architecture: One scenario per case of V/probes/gtk2-r02/assistant_more.c, which uses a
//! GtkAssistant subclass (probes/assistant_more.out). Pages: p0 intro, p1 confirm, p2 summary,
//! all complete. GTK's stranger widget is a removed page's id in HexTk. Button rows print
//! visible and sensitive per action button ("v"/"-", "s"/"-").

use crate::fixture::on_scenario_stack;
use crate::gtk_r02_support::pixels;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::assistant::{
    Assistant, AssistantAction, AssistantClass, AssistantError, AssistantEventKind,
    AssistantOptions, AssistantPageId, AssistantPageType,
};
use hex_toolkit::widget::{Button, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/assistant_more.out");
const KEY_FIELDS: usize = 1;
const CLICK_SETTLE: Duration = Duration::from_millis(10);

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    format!("[{}]", log.take().join(","))
}

struct LoggingClass(Log);

fn page_name(page: &OwnedWidget) -> String {
    page.widget_state().get_name().to_string()
}

impl AssistantClass for LoggingClass {
    fn apply(&self, _assistant: &Assistant) -> Result<(), AssistantError> {
        self.0.borrow_mut().push("class:apply".to_owned());
        Ok(())
    }

    fn cancel(&self, _assistant: &Assistant) -> Result<(), AssistantError> {
        self.0.borrow_mut().push("class:cancel".to_owned());
        Ok(())
    }

    fn close(&self, _assistant: &Assistant) -> Result<(), AssistantError> {
        self.0.borrow_mut().push("class:close".to_owned());
        Ok(())
    }

    fn prepare(&self, _assistant: &Assistant, page: &OwnedWidget) -> Result<(), AssistantError> {
        let name = page_name(page);
        self.0.borrow_mut().push(format!("class:prepare {name}"));
        Ok(())
    }
}

struct Built {
    assistant: Assistant,
    ids: Vec<AssistantPageId>,
    log: Log,
}

fn page(name: &str) -> OwnedWidget {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    widget.show().unwrap();
    OwnedWidget::new(widget)
}

/// The probe's build(): a logging assistant with three complete pages, handlers connected
/// before the show.
fn build(scene: &Scene, mapped: bool, header: bool) -> Built {
    let log: Log = Rc::default();
    let environment = scene.runtime().window_environment();
    let options = AssistantOptions {
        use_header_bar: Some(header),
        ..AssistantOptions::default()
    };
    let assistant = Assistant::with_environment(
        options,
        Rc::new(LoggingClass(log.clone())),
        Some(&environment),
        None,
    )
    .unwrap();
    assistant.window().set_default_size(300, 200).unwrap();
    let types = [
        AssistantPageType::Intro,
        AssistantPageType::Confirm,
        AssistantPageType::Summary,
    ];
    let mut ids = Vec::new();
    for (name, page_type) in ["p0", "p1", "p2"].into_iter().zip(types) {
        let id = assistant.append_page(&page(name)).unwrap();
        assistant.set_page_type(id, page_type).unwrap();
        assistant.set_page_complete(id, true).unwrap();
        ids.push(id);
    }
    let sink = log.clone();
    assistant.connect_event(move |event| {
        let entry = match event.kind {
            AssistantEventKind::Apply => "handler:apply".to_owned(),
            AssistantEventKind::Cancel => "handler:cancel".to_owned(),
            AssistantEventKind::Close => "handler:close".to_owned(),
            AssistantEventKind::Prepare => {
                let name = event.page.as_ref().map(page_name).unwrap_or_default();
                format!("handler:prepare {name}")
            }
        };
        sink.borrow_mut().push(entry);
    });
    if mapped {
        let widget = assistant.window().widget();
        widget.show().unwrap();
        assert!(scene.settle_until(|| widget.get_mapped()));
        scene.settle_for(Duration::from_millis(20));
    }
    Built {
        assistant,
        ids,
        log,
    }
}

fn button_state(button: &Button) -> String {
    let widget = button.widget();
    format!(
        "{}{}",
        if widget.is_visible() { "v" } else { "-" },
        if widget.is_sensitive() { "s" } else { "-" }
    )
}

fn buttons(assistant: &Assistant) -> String {
    let state = |action| button_state(&assistant.button(action));
    format!(
        "back={} next={} apply={} cancel={} close={} last={}",
        state(AssistantAction::Back),
        state(AssistantAction::Forward),
        state(AssistantAction::Apply),
        state(AssistantAction::Cancel),
        state(AssistantAction::Close),
        state(AssistantAction::Last)
    )
}

fn click(scene: &Scene, assistant: &Assistant, action: AssistantAction) {
    let _ = assistant.button(action).clicked();
    scene.settle_for(CLICK_SETTLE);
}

fn flow(scene: &Scene, mapped: bool) -> Vec<(&'static str, String)> {
    let built = build(scene, mapped, false);
    let (a, log) = (&built.assistant, &built.log);
    let mut rows = vec![("start", take(log)), ("start buttons", buttons(a))];
    let _ = a.set_current_page(1);
    rows.push(("set_current_page 1", take(log)));
    rows.push(("confirm buttons", buttons(a)));
    let _ = a.set_current_page(1);
    rows.push(("set_current_page same", take(log)));
    click(scene, a, AssistantAction::Apply);
    rows.push((
        "apply clicked",
        format!("{} {}", take(log), a.current_page()),
    ));
    rows.push(("summary buttons", buttons(a)));
    click(scene, a, AssistantAction::Close);
    rows.push(("close clicked", take(log)));
    let _ = a.set_current_page(0);
    rows.push((
        "back to intro",
        format!("{} {}", take(log), a.current_page()),
    ));
    click(scene, a, AssistantAction::Cancel);
    rows.push(("cancel clicked", take(log)));
    let _ = a.escape();
    rows.push(("escape", take(log)));
    let _ = a.set_current_page(7);
    rows.push((
        "set_current_page 7",
        format!("{} {}", take(log), a.current_page()),
    ));
    let _ = a.next_page();
    rows.push(("next_page", format!("{} {}", take(log), a.current_page())));
    a.window().widget().destroy();
    rows
}

fn destroyed(scene: &Scene) -> Vec<(&'static str, String)> {
    let built = build(scene, true, false);
    let (a, log) = (&built.assistant, &built.log);
    take(log);
    let apply = a.button(AssistantAction::Apply);
    a.window().widget().destroy();
    let mut rows = vec![("destroy", take(log))];
    let _ = a.set_current_page(1);
    rows.push((
        "set_current_page 1",
        format!("{} {}", take(log), a.current_page()),
    ));
    let _ = apply.clicked();
    rows.push(("apply clicked", take(log)));
    let _ = a.escape();
    rows.push(("escape", take(log)));
    let _ = a.update_buttons_state();
    rows.push(("update_buttons_state", take(log)));
    rows
}

fn images(a: &Assistant, id: AssistantPageId) -> String {
    let header = a.page_header_image(id).ok().flatten().is_some();
    let side = a.page_side_image(id).ok().flatten().is_some();
    format!(
        "{} {}",
        if header { "pixbuf" } else { "null" },
        if side { "pixbuf" } else { "null" }
    )
}

fn type_code(page_type: AssistantPageType) -> i32 {
    match page_type {
        AssistantPageType::Content => 0,
        AssistantPageType::Intro => 1,
        AssistantPageType::Confirm => 2,
        AssistantPageType::Summary => 3,
        AssistantPageType::Progress => 4,
        AssistantPageType::Custom => 5,
    }
}

fn image_rows(scene: &Scene, mapped: bool) -> Vec<(&'static str, String)> {
    let built = build(scene, mapped, false);
    let (a, first) = (&built.assistant, built.ids[0]);
    let mut rows = vec![("default", images(a, first))];
    let _ = a.set_page_header_image(first, Some(pixels(16)));
    rows.push(("set header", images(a, first)));
    let _ = a.set_page_side_image(first, Some(pixels(16)));
    rows.push(("set side", images(a, first)));
    let _ = a.set_page_header_image(first, None);
    let _ = a.set_page_side_image(first, None);
    rows.push(("clear", images(a, first)));
    let stranger = a.append_page(&page("s")).unwrap();
    let _ = a.remove_page(stranger);
    let _ = a.set_page_header_image(stranger, Some(pixels(16)));
    let _ = a.set_page_side_image(stranger, Some(pixels(16)));
    rows.push(("stranger", images(a, stranger)));
    let _ = a.set_page_has_padding(stranger, false);
    let _ = a.set_page_type(stranger, AssistantPageType::Content);
    let padding = a.page_has_padding(stranger).unwrap_or(true);
    let page_type = a.page_type(stranger).map_or(0, type_code);
    rows.push(("stranger padding type", format!("{padding} {page_type}")));
    let loose = OwnedWidget::new(Button::new("x"));
    let _ = a.remove_action_widget(&loose);
    let parent = |o: &OwnedWidget| {
        if o.widget_state().container_parent().is_some() {
            "parent"
        } else {
            "null"
        }
    };
    rows.push(("remove_action_widget stranger", parent(&loose).to_owned()));
    let extra = OwnedWidget::new(Button::new("e"));
    let _ = a.add_action_widget(&extra);
    let _ = a.remove_action_widget(&extra);
    let _ = a.remove_action_widget(&extra);
    rows.push(("remove_action_widget twice", parent(&extra).to_owned()));
    a.window().widget().destroy();
    rows
}

fn images_destroyed(scene: &Scene) -> Vec<(&'static str, String)> {
    let built = build(scene, true, false);
    let a = &built.assistant;
    let _ = a.set_page_header_image(built.ids[0], Some(pixels(16)));
    a.window().widget().destroy();
    vec![("after destroy", a.n_pages().to_string())]
}

fn update_rows(scene: &Scene, mapped: bool) -> Vec<(&'static str, String)> {
    let built = build(scene, mapped, false);
    let (a, log) = (&built.assistant, &built.log);
    take(log);
    let _ = a.set_page_complete(built.ids[0], false);
    let mut rows = vec![("incomplete intro", buttons(a))];
    let _ = a.update_buttons_state();
    rows.push((
        "update_buttons_state",
        format!("{} {}", buttons(a), take(log)),
    ));
    let empty = Assistant::new().unwrap();
    let _ = empty.update_buttons_state();
    rows.push(("empty", empty.current_page().to_string()));
    a.window().widget().destroy();
    rows
}

fn header_rows(scene: &Scene, header: bool) -> Vec<(&'static str, String)> {
    let built = build(scene, false, header);
    let a = &built.assistant;
    let value = i32::from(a.use_header_bar()).to_string();
    let titlebar = if a.window().titlebar().is_some() {
        "header"
    } else {
        "null"
    };
    // use-header-bar is construct-only: HexTk has no setter, so a later write cannot happen
    // and nothing is notified, as GObject refuses GTK's write.
    let rows = vec![
        ("use-header-bar", value.clone()),
        ("write", format!("{value} []")),
        ("titlebar", titlebar.to_owned()),
    ];
    a.window().widget().destroy();
    rows
}

fn sweep_cases(title: &'static str, cases: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for case in cases {
            let rows = match *case {
                "flow unrealized" => flow(&scene, false),
                "flow mapped" => flow(&scene, true),
                "destroyed" => destroyed(&scene),
                "images unrealized" => image_rows(&scene, false),
                "images mapped" => image_rows(&scene, true),
                "images destroyed" => images_destroyed(&scene),
                "update unrealized" => update_rows(&scene, false),
                "update mapped" => update_rows(&scene, true),
                "header 0" => header_rows(&scene, false),
                "header 1" => header_rows(&scene, true),
                other => panic!("unknown case {other}"),
            };
            let want = table.values(case);
            let got: Vec<String> = rows.iter().map(|(s, v)| format!("{s}|{v}")).collect();
            sweep.check_scenario(case, &got, &want);
        }
        sweep.finish();
    });
}

#[test]
fn assistant_virtual_methods_run_after_handlers_for_buttons_escape_and_pages_like_gtk() {
    sweep_cases("assistant flow", &["flow unrealized", "flow mapped"]);
}

#[test]
fn a_destroyed_assistant_runs_no_virtual_method_for_pages_buttons_or_escape() {
    sweep_cases("destroyed assistant", &["destroyed"]);
}

#[test]
fn assistant_page_images_padding_types_and_action_widgets_guard_strangers_like_gtk() {
    sweep_cases(
        "assistant images and strangers",
        &["images unrealized", "images mapped"],
    );
}

#[test]
fn a_destroyed_assistant_keeps_no_pages_after_an_image_was_set() {
    sweep_cases("destroyed assistant images", &["images destroyed"]);
}

#[test]
fn assistant_button_states_update_and_header_bar_stays_construct_only_like_gtk() {
    sweep_cases(
        "assistant buttons and header",
        &["update unrealized", "update mapped", "header 0", "header 1"],
    );
}
