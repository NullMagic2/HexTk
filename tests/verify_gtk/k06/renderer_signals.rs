//! Module: hex_toolkit.tests.verify_gtk.k06.renderer_signals
//! Purpose: Replay the cell renderer signal scenarios (text editing finished, canceled, by
//! entry activation, finished twice, after stop_editing, restarted; self-disconnecting edited
//! and toggled handlers; a toggled handler flipping active) alone and orphaned, against GTK.
//! Created: 2026-11-23
//! Architecture: probes/renderer_signals.out (V/probes/gtk-k06/renderer_signals.c) holds one
//! row per logged entry, keyed state|scenario and compared position by position. The editor
//! gets the host's start_editing call, as a tree view gives it.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, Placed, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{
    CellActivation, CellEditable, CellRenderContext, CellRenderer, CellRendererFlags,
    CellRendererText, CellRendererToggle,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/renderer_signals.out");
const KEY_FIELDS: usize = 2;
const STATES: [&str; 2] = ["alone", "orphaned"];

type Log = Rc<RefCell<Vec<(String, String)>>>;

struct Ctx {
    scene: Scene,
    host: CellRenderContext,
    log: Log,
    scenario: Rc<RefCell<&'static str>>,
}

impl Ctx {
    fn logger(&self) -> impl Fn(String) + Clone + 'static {
        let log = self.log.clone();
        let scenario = self.scenario.clone();
        move |entry| {
            log.borrow_mut()
                .push((scenario.borrow().to_string(), entry))
        }
    }

    fn scenario(&self, name: &'static str) {
        *self.scenario.borrow_mut() = name;
    }

    fn place(&self, renderer: &CellRenderer, state: &str) -> Option<Placed> {
        crate::gtk_k06_support::place_renderer(&self.scene, renderer, state)
    }

    fn start(&self, renderer: &CellRenderer, path: &str) -> Option<CellEditable> {
        let area = PixelRect::new(0, 0, 100, 30).unwrap();
        let activation = CellActivation {
            event: None,
            path: path.to_owned(),
            background_area: area,
            cell_area: area,
            flags: CellRendererFlags::default(),
        };
        let editor = renderer
            .start_editing(&self.host, &activation)
            .ok()
            .flatten()?;
        editor.start_editing().unwrap();
        let log = self.logger();
        editor.connect_editing_done(move |_| log("editing-done".to_owned()));
        let log = self.logger();
        editor.connect_remove_widget(move |_| log("remove-widget".to_owned()));
        Some(editor)
    }

    fn editable_text(&self) -> CellRendererText {
        let text = CellRendererText::new();
        text.set_text(Some("abc")).unwrap();
        text.set_editable(true).unwrap();
        let renderer = text.renderer();
        let log = self.logger();
        renderer
            .connect_editing_started(move |event| log(format!("editing-started:{}", event.path)));
        let log = self.logger();
        renderer.connect_editing_canceled(move |_| log("editing-canceled".to_owned()));
        let log = self.logger();
        text.connect_edited(move |event| log(format!("edited:{}:{}", event.path, event.new_text)));
        text
    }
}

fn set_text(editor: &CellEditable, text: &str) {
    editor.entry().set_text(text).unwrap();
}

fn drop_editor(editor: Option<CellEditable>) {
    if let Some(editor) = editor {
        editor.widget().destroy();
    }
}

fn text_scenarios(ctx: &Ctx, state: &str) {
    ctx.scenario("finish");
    let text = ctx.editable_text();
    let renderer = text.renderer();
    let _placed = ctx.place(&renderer, state);
    let editor = ctx.start(&renderer, "3").unwrap();
    set_text(&editor, "xyz");
    editor.editing_done();
    (ctx.logger())(format!("editing={}", renderer.snapshot().editing));
    editor.remove_widget();
    ctx.scenario("finish twice");
    editor.editing_done();
    drop_editor(Some(editor));

    ctx.scenario("cancel");
    let text = ctx.editable_text();
    let renderer = text.renderer();
    let _placed = ctx.place(&renderer, state);
    let editor = ctx.start(&renderer, "1").unwrap();
    set_text(&editor, "xyz");
    editor.set_editing_canceled(true);
    editor.editing_done();
    drop_editor(Some(editor));

    ctx.scenario("activate entry");
    let text = ctx.editable_text();
    let renderer = text.renderer();
    let _placed = ctx.place(&renderer, state);
    let editor = ctx.start(&renderer, "2").unwrap();
    set_text(&editor, "q");
    editor.entry().activate().unwrap();
    drop_editor(Some(editor));

    ctx.scenario("stop editing");
    let text = ctx.editable_text();
    let renderer = text.renderer();
    let _placed = ctx.place(&renderer, state);
    let editor = ctx.start(&renderer, "4").unwrap();
    renderer.stop_editing(false);
    (ctx.logger())("stopped".to_owned());
    set_text(&editor, "late");
    editor.editing_done();
    drop_editor(Some(editor));

    ctx.scenario("restart");
    let text = ctx.editable_text();
    let renderer = text.renderer();
    let _placed = ctx.place(&renderer, state);
    let first = ctx.start(&renderer, "5").unwrap();
    let second = ctx.start(&renderer, "6").unwrap();
    set_text(&first, "old");
    first.editing_done();
    set_text(&second, "new");
    second.editing_done();
    drop_editor(Some(first));
    drop_editor(Some(second));

    ctx.scenario("edited once");
    let text = ctx.editable_text();
    let renderer = text.renderer();
    let _placed = ctx.place(&renderer, state);
    let once: Rc<Cell<Option<HandlerId>>> = Rc::new(Cell::new(None));
    let (log, handle, weak) = (ctx.logger(), once.clone(), text.clone());
    once.set(Some(text.connect_edited(move |event| {
        log(format!("edited-once:{}:{}", event.path, event.new_text));
        if let Some(id) = handle.take() {
            weak.disconnect_edited(id);
        }
    })));
    let log = ctx.logger();
    text.connect_edited_after(move |event| {
        log(format!("edited:{}:{}:user2", event.path, event.new_text))
    });
    for path in ["7", "8"] {
        let editor = ctx.start(&renderer, path).unwrap();
        editor.editing_done();
        drop_editor(Some(editor));
    }

    ctx.scenario("editing notify");
    let text = ctx.editable_text();
    let renderer = text.renderer();
    let _placed = ctx.place(&renderer, state);
    let log = ctx.logger();
    renderer.connect_notify(None, move |notify| log(format!("notify:{}", notify.name)));
    let editor = ctx.start(&renderer, "9");
    if let Some(editor) = &editor {
        editor.editing_done();
    }
    drop_editor(editor);
}

fn toggle_scenarios(ctx: &Ctx, state: &str) {
    let area = PixelRect::new(0, 0, 100, 30).unwrap();
    let activate = |renderer: &CellRenderer, path: &str| {
        let activation = CellActivation {
            event: None,
            path: path.to_owned(),
            background_area: area,
            cell_area: area,
            flags: CellRendererFlags::default(),
        };
        renderer.activate(&ctx.host, &activation).unwrap_or(false)
    };
    ctx.scenario("toggle flip");
    let toggle = CellRendererToggle::new();
    let renderer = toggle.renderer();
    let _placed = ctx.place(&renderer, state);
    let (log, flip) = (ctx.logger(), toggle.clone());
    toggle.connect_toggled(move |event| {
        log(format!("toggled:{}:{}", event.path, flip.get_active()));
        let _ = flip.set_active(!flip.get_active());
    });
    let log = ctx.logger();
    toggle.connect_toggled_after(move |event| log(format!("toggled-after:{}", event.path)));
    let log = ctx.logger();
    renderer.connect_notify(None, move |notify| log(format!("notify:{}", notify.name)));
    for _ in 0..2 {
        let ok = activate(&renderer, "0");
        (ctx.logger())(format!("activate={ok} active={}", toggle.get_active()));
    }

    ctx.scenario("toggle once");
    let toggle = CellRendererToggle::new();
    let renderer = toggle.renderer();
    let _placed = ctx.place(&renderer, state);
    let once: Rc<Cell<Option<HandlerId>>> = Rc::new(Cell::new(None));
    let (log, handle, weak) = (ctx.logger(), once.clone(), toggle.clone());
    once.set(Some(toggle.connect_toggled(move |event| {
        log(format!("toggled-once:{}", event.path));
        if let Some(id) = handle.take() {
            weak.disconnect_toggled(id);
        }
    })));
    let log = ctx.logger();
    toggle.connect_toggled_after(move |event| log(format!("toggled-after:{}", event.path)));
    for path in ["0", "1"] {
        activate(&renderer, path);
    }
}

fn run(title: &'static str, scenarios: fn(&Ctx, &str), names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let ctx = Ctx {
            host: CellRenderContext::for_widget(&widget).unwrap(),
            scene,
            log: Rc::default(),
            scenario: Rc::new(RefCell::new("")),
        };
        let mut sweep = Sweep::new(title);
        for state in STATES {
            ctx.log.borrow_mut().clear();
            scenarios(&ctx, state);
            for name in names {
                let got: Vec<String> = ctx
                    .log
                    .borrow()
                    .iter()
                    .filter(|(scenario, _)| scenario == name)
                    .map(|(_, entry)| entry.clone())
                    .collect();
                let want = table.values(&format!("{state}|{name}"));
                sweep.check_scenario(&format!("{name} [{state}]"), &got, &want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn text_renderer_editing_signals_follow_gtk_alone_and_orphaned() {
    run(
        "text editing signals",
        text_scenarios,
        &[
            "finish",
            "finish twice",
            "cancel",
            "activate entry",
            "stop editing",
            "restart",
            "edited once",
            "editing notify",
        ],
    );
}

#[test]
fn toggle_renderer_toggled_handlers_follow_gtk_alone_and_orphaned() {
    run(
        "toggle signals",
        toggle_scenarios,
        &["toggle flip", "toggle once"],
    );
}
