//! Module: hex_toolkit.tests.verify_gtk.r03.view_more
//! Purpose: Cover the GtkTextView leftovers of gtk-k04 against GTK 3.24: the extend-selection,
//! insert-emoji, populate-popup and preedit-changed signal steps, class handlers for edge
//! emissions, the draw_layer layer order and create_buffer at construction.
//! Created: 2026-11-27
//! Architecture: Rows come from V/probes/gtk2-r03/view_more.c (probes/view_more.out). Signal
//! rows run on a mapped view of "hello world" with the cursor at 5 in the k04 signal steps;
//! class-handler rows use a logging TextViewClass that chains to the defaults. The emoji chooser
//! is a recording stub (GTK builds its own popover); destroyed rows follow terminal destroy.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::TextBuffer;
use hex_toolkit::entry::{EntryDeleteType, EntryMovementStep};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::im_context::ImMulticontext;
use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::text_view::{
    TextExtendSelection, TextView, TextViewAction, TextViewClass, TextViewDeleteRequest,
    TextViewEmojiChooser, TextViewError, TextViewExtendSelectionRequest, TextViewLayer,
    TextViewMoveRequest, TextViewPopupRequest, TextViewStyledLayout, WeakTextView,
};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/view_more.out");
/// The probe's spin_ms(50) after placing and its spin_ms(100) after the emissions; HexTk's
/// clipboard and popup round trips run on the main context.
const PLACE_SETTLE: Duration = Duration::from_millis(50);
const SETTLE: Duration = Duration::from_millis(300);
const MODES: [&str; 4] = [
    "live",
    "self-disconnect",
    "destroy-in-handler",
    "after-destroy",
];
const KEY_E: u32 = 0x65;
const KEY_DEAD_ACUTE: u32 = 0xfe51;
const DRAW_WIDTH: u32 = 100;
const DRAW_HEIGHT: u32 = 80;
/// Terminal destroy: after destroy no later handler or class handler runs and the input method
/// is refused; GTK's disposed view computes the range, presents its chooser, or crashes.
const DESTROYED_ROWS: [(&str, &str); 5] = [
    (
        "extend-selection destroy-in-handler",
        "hello world|5|5|error|1 0",
    ),
    (
        "extend-selection after-destroy",
        "hello world|5|5|error|0 0",
    ),
    (
        "insert-emoji destroy-in-handler",
        "hello world|5|5|chooser none|1 0",
    ),
    (
        "insert-emoji after-destroy",
        "hello world|5|5|chooser none|0 0",
    ),
    ("preedit-changed after-destroy", "hello world|5|5| 0|0 0"),
];

fn key_event(keyval: u32) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    let text = char::from_u32(keyval)
        .filter(|_| keyval < 0x100)
        .map(|c| c.to_string().into_bytes())
        .unwrap_or_default();
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval,
            hardware_keycode: 0,
            group: 0,
            is_modifier: false,
            text,
        })
        .unwrap();
    event
}

fn offset_of(buffer: &TextBuffer, insert: bool) -> usize {
    let mark = if insert {
        buffer.get_insert()
    } else {
        buffer.get_selection_bound()
    };
    buffer.iter_at_mark_object(&mark).unwrap().offset()
}

/// The handler side of one signal row.
#[derive(Clone, Default)]
struct Steps {
    calls: Rc<Cell<u32>>,
    later: Rc<Cell<u32>>,
    id: Rc<Cell<Option<HandlerId>>>,
    view: Rc<RefCell<Option<WeakTextView>>>,
    mode: Rc<RefCell<String>>,
    extra: Rc<RefCell<String>>,
}

impl Steps {
    fn first(&self) {
        self.calls.set(self.calls.get() + 1);
        let view = self.view.borrow().as_ref().and_then(WeakTextView::upgrade);
        let Some(view) = view else {
            return;
        };
        match self.mode.borrow().as_str() {
            "self-disconnect" => {
                if let Some(id) = self.id.take() {
                    view.disconnect(id);
                }
            }
            "destroy-in-handler" => view.widget().destroy(),
            _ => {}
        }
    }

    fn second(&self) {
        self.later.set(self.later.get() + 1);
    }
}

fn connect(view: &TextView, signal: &str, steps: &Steps, first: bool) -> HandlerId {
    let s = steps.clone();
    match signal {
        "extend-selection" => view.connect_extend_selection(move |_| {
            if first {
                s.first()
            } else {
                s.second()
            }
            false
        }),
        "insert-emoji" => view.connect_action(TextViewAction::InsertEmoji, move |_| {
            if first { s.first() } else { s.second() }
        }),
        "populate-popup" => {
            view.connect_populate_popup(move |_| if first { s.first() } else { s.second() })
        }
        "preedit-changed" => view.connect_preedit_changed(move |preedit| {
            if first {
                s.extra.borrow_mut().push_str(&format!("[{preedit}]"));
                s.first();
            } else {
                s.second();
            }
        }),
        other => panic!("no signal {other}"),
    }
}

fn emit(
    scene: &Scene,
    view: &TextView,
    buffer: &TextBuffer,
    signal: &str,
    steps: &Steps,
    shown: &Cell<bool>,
) {
    match signal {
        "extend-selection" => {
            let location = buffer.iter_at_offset(7).unwrap();
            let extra = match view.extend_selection(TextExtendSelection::Word, location) {
                Ok((start, end, handled)) => {
                    format!("{} {} {}", u8::from(handled), start.offset(), end.offset())
                }
                Err(_) => "error".to_owned(),
            };
            steps.extra.replace(extra);
        }
        "insert-emoji" => {
            let _ = view.emit_action(TextViewAction::InsertEmoji, false);
            let state = if shown.get() { "shown" } else { "none" };
            steps.extra.replace(format!("chooser {state}"));
        }
        "populate-popup" => {
            let seen = || steps.calls.get() + steps.later.get();
            let before = seen();
            let _ = view.emit_action(TextViewAction::PopulatePopup, false);
            // The targets round trip has no fixed duration (GTK's probe spins 200 ms): wait for
            // the emission's handlers, or for a destroyed view that will emit nothing.
            scene.settle_until(|| seen() > before || view.widget().is_destroyed());
            steps.extra.replace("popup".to_owned());
        }
        "preedit-changed" => {
            let handled = view
                .im_context_filter_keypress(&key_event(KEY_DEAD_ACUTE))
                .unwrap_or(false);
            steps
                .extra
                .borrow_mut()
                .push_str(&format!(" {}", u8::from(handled)));
        }
        other => panic!("no signal {other}"),
    }
}

/// A chooser stub recording that insert-emoji presented it.
fn emoji_stub(shown: Rc<Cell<bool>>) -> TextViewEmojiChooser {
    TextViewEmojiChooser {
        root: WidgetState::new(),
        present: Rc::new(move |_| {
            shown.set(true);
            Ok(())
        }),
    }
}

fn sweep_signals(title: &'static str, signals: &'static [&'static str]) {
    on_scenario_stack(move || {
        let rows = crate::gtk_k04_support::section(TABLE, "sig");
        let table = ProbeTable::parse(&rows, 3);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for signal in signals {
            for mode in MODES {
                let buffer = TextBuffer::from_text("hello world").unwrap();
                let view = TextView::new_with_buffer(buffer.clone()).unwrap();
                let shown = Rc::new(Cell::new(false));
                view.set_emoji_chooser(Some(emoji_stub(shown.clone())));
                let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
                scene.settle_for(PLACE_SETTLE);
                buffer
                    .place_cursor(buffer.iter_at_offset(5).unwrap())
                    .unwrap();
                let steps = Steps::default();
                steps.view.replace(Some(view.downgrade()));
                steps.mode.replace(mode.to_owned());
                steps.id.set(Some(connect(&view, signal, &steps, true)));
                connect(&view, signal, &steps, false);
                if mode == "after-destroy" {
                    view.widget().destroy();
                }
                emit(&scene, &view, &buffer, signal, &steps, &shown);
                if mode == "self-disconnect" {
                    if *signal == "preedit-changed" {
                        let _ = view.im_context_filter_keypress(&key_event(KEY_E));
                    } else {
                        emit(&scene, &view, &buffer, signal, &steps, &shown);
                    }
                }
                scene.settle_for(SETTLE);
                let got = format!(
                    "{}|{}|{}|{}|{} {}",
                    buffer.text(),
                    offset_of(&buffer, true),
                    offset_of(&buffer, false),
                    steps.extra.borrow(),
                    steps.calls.get(),
                    steps.later.get()
                );
                let key = format!("{signal} {mode}");
                let mut want = table.want(&format!("sig|{signal}|{mode}"));
                if let Some((_, named)) = DESTROYED_ROWS.iter().find(|(k, _)| *k == key) {
                    want = named;
                }
                sweep.check(signal, mode, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn text_view_extend_selection_and_preedit_signals_dispatch_reenter_and_end_with_the_view() {
    sweep_signals(
        "view extend-selection and preedit-changed",
        &["extend-selection", "preedit-changed"],
    );
}

#[test]
fn text_view_emoji_and_popup_signals_dispatch_reenter_and_end_with_the_view_like_gtk() {
    sweep_signals(
        "view insert-emoji and populate-popup",
        &["insert-emoji", "populate-popup"],
    );
}

/// Logs each class handler (draw layers only while layers is set) and chains to the default.
struct LogClass {
    log: Rc<RefCell<Vec<String>>>,
    layers: Rc<Cell<bool>>,
}

impl LogClass {
    fn note(&self, entry: String) {
        self.log.borrow_mut().push(entry);
    }
}

fn delete_number(kind: EntryDeleteType) -> i32 {
    match kind {
        EntryDeleteType::Characters => 0,
        EntryDeleteType::WordEnds => 1,
        EntryDeleteType::Words => 2,
        EntryDeleteType::DisplayLines => 3,
        EntryDeleteType::DisplayLineEnds => 4,
        EntryDeleteType::ParagraphEnds => 5,
        EntryDeleteType::Paragraphs => 6,
        EntryDeleteType::Whitespace => 7,
    }
}

fn step_number(step: EntryMovementStep) -> i32 {
    match step {
        EntryMovementStep::LogicalPositions => 0,
        EntryMovementStep::VisualPositions => 1,
        EntryMovementStep::Words => 2,
        EntryMovementStep::DisplayLines => 3,
        EntryMovementStep::DisplayLineEnds => 4,
        EntryMovementStep::Paragraphs => 5,
        EntryMovementStep::ParagraphEnds => 6,
        EntryMovementStep::Pages => 7,
        EntryMovementStep::BufferEnds => 8,
        EntryMovementStep::HorizontalPages => 9,
    }
}

impl TextViewClass for LogClass {
    fn move_cursor(&self, request: &TextViewMoveRequest) -> Result<(), TextViewError> {
        self.note(format!(
            "move_cursor {} {} {}",
            step_number(request.step),
            request.count,
            u8::from(request.extend_selection)
        ));
        request
            .view
            .move_cursor_default(request.step, request.count, request.extend_selection)
    }

    fn delete_from_cursor(&self, request: &TextViewDeleteRequest) -> Result<(), TextViewError> {
        let kind = delete_number(request.kind);
        self.note(format!("delete_from_cursor {kind} {}", request.count));
        request
            .view
            .delete_from_cursor_default(request.kind, request.count)
    }

    fn extend_selection(
        &self,
        request: &TextViewExtendSelectionRequest,
    ) -> Result<bool, TextViewError> {
        let granularity = match request.granularity {
            TextExtendSelection::Word => 0,
            TextExtendSelection::Line => 1,
        };
        self.note(format!(
            "extend_selection {granularity} {}",
            request.location.offset()
        ));
        request.view.extend_selection_default(request)
    }

    fn draw_layer(
        &self,
        _view: &TextView,
        layer: TextViewLayer,
        _layout: &TextViewStyledLayout,
        _fills: &mut Vec<hex_toolkit::vector_render::VectorFill>,
    ) -> Result<(), TextViewError> {
        if self.layers.get() {
            let name = match layer {
                TextViewLayer::Below => "below",
                TextViewLayer::Above => "above",
                TextViewLayer::BelowText => "below-text",
                TextViewLayer::AboveText => "above-text",
            };
            self.note(name.to_owned());
        }
        Ok(())
    }

    fn create_buffer(&self, _view: &TextView) -> Result<TextBuffer, TextViewError> {
        self.note("create_buffer".to_owned());
        Ok(TextBuffer::new())
    }

    fn insert_at_cursor(&self, view: &TextView, text: &str) -> Result<(), TextViewError> {
        self.note(format!("insert_at_cursor [{text}]"));
        view.insert_at_cursor_default(text)
    }

    fn backspace(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("backspace".to_owned());
        view.backspace_default()
    }

    fn toggle_overwrite(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("toggle_overwrite".to_owned());
        view.set_overwrite(!view.get_overwrite())
    }

    fn set_anchor(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("set_anchor".to_owned());
        view.set_anchor_default()
    }

    fn copy_clipboard(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("copy_clipboard".to_owned());
        view.schedule_clipboard(TextViewAction::CopyClipboard)
            .map(|_| ())
    }

    fn cut_clipboard(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("cut_clipboard".to_owned());
        view.schedule_clipboard(TextViewAction::CutClipboard)
            .map(|_| ())
    }

    fn paste_clipboard(&self, view: &TextView) -> Result<(), TextViewError> {
        self.note("paste_clipboard".to_owned());
        view.schedule_clipboard(TextViewAction::PasteClipboard)
            .map(|_| ())
    }

    fn insert_emoji(&self, _view: &TextView) -> Result<(), TextViewError> {
        self.note("insert_emoji".to_owned());
        Ok(())
    }

    fn populate_popup_content(&self, _request: &TextViewPopupRequest) -> Result<(), TextViewError> {
        self.note("populate_popup".to_owned());
        Ok(())
    }
}

struct Logged {
    view: TextView,
    log: Rc<RefCell<Vec<String>>>,
    layers: Rc<Cell<bool>>,
}

fn logged_view(buffer: Option<TextBuffer>) -> Logged {
    let log = Rc::new(RefCell::new(Vec::new()));
    let layers = Rc::new(Cell::new(false));
    let class = Rc::new(LogClass {
        log: log.clone(),
        layers: layers.clone(),
    });
    let view = TextView::with_class(buffer, ImMulticontext::default().context(), class).unwrap();
    Logged { view, log, layers }
}

/// One edge row: name, text, cursor, bound, editable.
type Edge = (&'static str, &'static str, i64, i64, bool);

const EDITING_EDGES: [Edge; 15] = [
    ("backspace at start", "hello", 0, 0, true),
    ("backspace read-only", "hello", 3, 3, false),
    ("backspace empty", "", 0, 0, true),
    ("delete zero", "hello world", 5, 5, true),
    ("delete far back", "hello world", 5, 5, true),
    ("delete words far", "hello world", 2, 2, true),
    ("delete read-only", "hello world", 5, 5, false),
    ("delete selection", "hello world", 1, 4, true),
    ("insert empty", "hello", 5, 5, true),
    ("insert read-only", "hello", 5, 5, false),
    ("insert over selection", "hello", 1, 4, true),
    ("move zero", "hello world", 3, 3, true),
    ("move ends", "hello world", 3, 3, true),
    ("move far back", "hello world", 3, 3, true),
    ("move empty", "", 0, 0, true),
];

const ACTION_EDGES: [Edge; 11] = [
    ("copy no selection", "hello", 2, 2, true),
    ("cut read-only", "hello", 1, 4, false),
    ("cut no selection", "hello", 2, 2, true),
    ("paste read-only", "hello", 2, 2, false),
    ("extend line end", "one\ntwo", 7, 7, true),
    ("extend word empty", "", 0, 0, true),
    ("extend word space", "ab  cd", 3, 3, true),
    ("emoji read-only", "hello", 2, 2, false),
    ("anchor empty", "", 0, 0, true),
    ("overwrite twice", "hello", 2, 2, true),
    ("overwrite read-only", "hello", 2, 2, false),
];

const POPUP_EDGES: [Edge; 3] = [
    ("popup menu", "hello", 2, 2, true),
    ("popup read-only empty", "", 0, 0, false),
    ("popup destroyed", "hello", 2, 2, true),
];

fn edge_trigger(view: &TextView, buffer: &TextBuffer, log: &Rc<RefCell<Vec<String>>>, name: &str) {
    let action = |action| {
        let _ = view.emit_action(action, false);
    };
    match name {
        n if n.starts_with("backspace") => action(TextViewAction::Backspace),
        n if n.starts_with("copy") => action(TextViewAction::CopyClipboard),
        n if n.starts_with("cut") => action(TextViewAction::CutClipboard),
        n if n.starts_with("paste") => action(TextViewAction::PasteClipboard),
        "delete zero" => drop(view.delete_from_cursor(EntryDeleteType::Characters, 0)),
        "delete far back" => drop(view.delete_from_cursor(EntryDeleteType::Characters, -100)),
        "delete words far" => drop(view.delete_from_cursor(EntryDeleteType::Words, 100)),
        "delete read-only" | "delete selection" => {
            drop(view.delete_from_cursor(EntryDeleteType::Characters, 1))
        }
        "insert empty" => drop(view.insert_at_cursor("")),
        n if n.starts_with("insert") => drop(view.insert_at_cursor("Z")),
        "move zero" => drop(view.move_cursor(EntryMovementStep::LogicalPositions, 0, false)),
        "move ends" => drop(view.move_cursor(EntryMovementStep::BufferEnds, 1, true)),
        "move far back" => drop(view.move_cursor(EntryMovementStep::LogicalPositions, -100, false)),
        "move empty" => drop(view.move_cursor(EntryMovementStep::Words, 2, false)),
        n if n.starts_with("extend") => {
            let location = buffer.iter_at_mark_object(&buffer.get_insert()).unwrap();
            let granularity = if n.contains("line") {
                TextExtendSelection::Line
            } else {
                TextExtendSelection::Word
            };
            if let Ok((start, end, handled)) = view.extend_selection(granularity, location) {
                log.borrow_mut().push(format!(
                    "result {} {} {}",
                    u8::from(handled),
                    start.offset(),
                    end.offset()
                ));
            }
        }
        n if n.starts_with("emoji") => action(TextViewAction::InsertEmoji),
        n if n.starts_with("anchor") => action(TextViewAction::SetAnchor),
        "overwrite twice" => {
            action(TextViewAction::ToggleOverwrite);
            action(TextViewAction::ToggleOverwrite);
        }
        n if n.starts_with("overwrite") => action(TextViewAction::ToggleOverwrite),
        n if n.starts_with("popup") => action(TextViewAction::PopulatePopup),
        other => panic!("no edge {other}"),
    }
}

fn sweep_edges(title: &'static str, edges: &'static [Edge]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for (name, text, cursor, bound, editable) in edges {
            let buffer = TextBuffer::from_text(text).unwrap();
            let logged = logged_view(Some(buffer.clone()));
            let view = &logged.view;
            view.set_editable(*editable).unwrap();
            let _placed = scene.place(&OwnedWidget::new(view.clone()), Phase::Mapped);
            if let Ok(clipboard) = view
                .widget()
                .get_clipboard(SelectionTarget::new("CLIPBOARD").unwrap())
            {
                let future = clipboard.set_text("clip");
                let _ = scene.runtime().context().spawn_local(async move {
                    let _ = future.await;
                });
            }
            scene.settle_for(PLACE_SETTLE);
            buffer
                .select_range(
                    buffer.iter_at_offset(*cursor).unwrap(),
                    buffer.iter_at_offset(*bound).unwrap(),
                )
                .unwrap();
            if name.contains("destroyed") {
                view.widget().destroy();
            }
            logged.log.borrow_mut().clear();
            edge_trigger(view, &buffer, &logged.log, name);
            scene.settle_for(SETTLE);
            if name.starts_with("popup") && !name.contains("destroyed") {
                // The targets round trip has no fixed duration: wait for the popup itself.
                assert!(
                    scene.settle_until(|| view.active_popup().is_some()),
                    "{name} pops up"
                );
            }
            let got = format!(
                "[{}]|{} {} {} {}",
                logged.log.borrow().join(","),
                buffer.text().replace('\n', "/"),
                offset_of(&buffer, true),
                offset_of(&buffer, false),
                u8::from(view.get_overwrite())
            );
            sweep.check(
                name,
                "mapped",
                got.as_str(),
                table.want(&format!("vfb|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn text_view_editing_class_handlers_take_edge_emissions_like_gtk() {
    sweep_edges("view editing edges", &EDITING_EDGES);
}

#[test]
fn text_view_clipboard_selection_and_toggle_class_handlers_take_edge_emissions_like_gtk() {
    sweep_edges("view action edges", &ACTION_EDGES);
}

#[test]
fn text_view_populate_popup_class_handler_runs_for_every_menu_until_destroy_like_gtk() {
    sweep_edges("view popup edges", &POPUP_EDGES);
}

#[test]
fn text_view_draw_layer_runs_below_and_above_the_text_in_gtk_order_until_destroy() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let scene = Scene::open();
        let mut sweep = Sweep::new("view draw_layer");
        for (name, text, destroy) in [
            ("text", "hello", false),
            ("empty", "", false),
            ("destroyed", "hello", true),
        ] {
            let logged = logged_view(Some(TextBuffer::from_text(text).unwrap()));
            let _placed = scene.place(&OwnedWidget::new(logged.view.clone()), Phase::Mapped);
            scene.settle_for(PLACE_SETTLE);
            if destroy {
                logged.view.widget().destroy();
            }
            logged.log.borrow_mut().clear();
            logged.layers.set(true);
            let _ = logged.view.render_styled_viewport(DRAW_WIDTH, DRAW_HEIGHT);
            logged.layers.set(false);
            let got = format!("[{}]", logged.log.borrow().join(","));
            sweep.check(
                name,
                "draw",
                got.as_str(),
                table.want(&format!("draw|{name}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn text_view_create_buffer_runs_at_construction_and_after_an_unset_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("view create_buffer");
        let take = |log: &Rc<RefCell<Vec<String>>>| {
            format!(
                "[{}]",
                log.borrow_mut().drain(..).collect::<Vec<_>>().join(",")
            )
        };
        let lazy = logged_view(None);
        sweep.check(
            "construct",
            "lazy",
            take(&lazy.log),
            table.want("create|construct").to_owned(),
        );
        let _ = lazy.view.get_buffer();
        sweep.check(
            "first get",
            "lazy",
            take(&lazy.log),
            table.want("create|first get").to_owned(),
        );
        lazy.view.set_buffer(None).unwrap();
        lazy.view.set_buffer(None).unwrap();
        let _ = lazy.view.get_buffer();
        let _ = lazy.view.get_buffer();
        let want = table.want("create|after double unset").to_owned();
        sweep.check("after double unset", "lazy", take(&lazy.log), want);
        let given = logged_view(Some(TextBuffer::new()));
        let _ = given.view.get_buffer();
        let want = table.want("create|given buffer").to_owned();
        sweep.check("given buffer", "explicit", take(&given.log), want);
        sweep.finish();
    });
}
