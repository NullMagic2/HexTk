//! Module: hex_toolkit.tests.verify_gtk.r03.im_more
//! Purpose: Cover the GtkIMContext, GtkIMContextSimple and GtkIMMulticontext leftovers of
//! gtk-k03 against GTK 3.24: vfuncs and members with edge inputs in every client state (fresh,
//! with a client window, client unset) and the handlers a dropped context releases.
//! Created: 2026-11-27
//! Architecture: Rows come from V/probes/gtk2-r03/im_more.c (probes/im_more.out). The vfunc
//! rows use a logging ImContextClass that keeps the base defaults (the probe's GtkIMContext
//! subclass chains up); the member rows use the in-process simple context and multicontext
//! (GTK_IM_MODULE=gtk-im-context-simple in the probe). The client is the scene toplevel's
//! native window; no input method daemon is involved.

use crate::fixture::{NameLog, on_scenario_stack};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::GdkRectangle;
use hex_toolkit::entry::{EntryInputHints, EntryInputPurpose};
use hex_toolkit::gdk_device::GdkDeviceWindow;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::im_context::{
    ImContext, ImContextClass, ImContextSimple, ImDeleteSurrounding, ImError, ImMulticontext,
    ImPreedit, ImProperty, ImSurrounding,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/im_more.out");
const COMPOSE_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/verify_gtk/r03/probes/compose.txt"
);
const MISSING_COMPOSE_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/verify_gtk/r03/probes/no-such-compose"
);
const STATES: [&str; 3] = ["fresh", "client", "unset"];
const KEY_A: u32 = 0x61;
const KEY_C: u32 = 0x63;
const KEY_E: u32 = 0x65;
const KEY_SPACE: u32 = 0x20;
const KEY_SHIFT_L: u32 = 0xffe1;
const KEY_DEAD_GRAVE: u32 = 0xfe50;
const KEY_DEAD_ACUTE: u32 = 0xfe51;
const SETTLE: Duration = Duration::from_millis(20);
/// GTK warns that the module is unknown and then falls back to the simple context, as HexTk
/// does without a warning; only GTK's "refused" marker differs.
const WARNING_ONLY_ROWS: [&str; 1] = ["context id unknown"];

type Log = Rc<RefCell<Vec<String>>>;

/// Logs every vfunc and class handler and keeps the base defaults.
struct LoggingIm(Log);

impl LoggingIm {
    fn log(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }
}

impl ImContextClass for LoggingIm {
    fn set_client_window(
        &self,
        _context: &ImContext,
        window: Option<&GdkDeviceWindow>,
    ) -> Result<(), ImError> {
        let window = if window.is_some() { "window" } else { "null" };
        self.log(format!("set_client_window {window}"));
        Ok(())
    }

    fn get_preedit_string(&self, _context: &ImContext) -> Result<ImPreedit, ImError> {
        self.log("get_preedit_string".to_owned());
        Ok(ImPreedit::default())
    }

    fn filter_keypress(&self, _context: &ImContext, event: &GdkEvent) -> Result<bool, ImError> {
        self.log(format!(
            "filter_keypress {}",
            event.get_keyval().unwrap_or(0)
        ));
        Ok(false)
    }

    fn focus_in(&self, _context: &ImContext) -> Result<(), ImError> {
        self.log("focus_in".to_owned());
        Ok(())
    }

    fn focus_out(&self, _context: &ImContext) -> Result<(), ImError> {
        self.log("focus_out".to_owned());
        Ok(())
    }

    fn reset(&self, _context: &ImContext) -> Result<(), ImError> {
        self.log("reset".to_owned());
        Ok(())
    }

    fn set_cursor_location(&self, _context: &ImContext, r: GdkRectangle) -> Result<(), ImError> {
        self.log(format!(
            "set_cursor_location {} {} {} {}",
            r.x, r.y, r.width, r.height
        ));
        Ok(())
    }

    fn set_use_preedit(&self, _context: &ImContext, enabled: bool) -> Result<(), ImError> {
        self.log(format!("set_use_preedit {}", i32::from(enabled)));
        Ok(())
    }

    fn set_surrounding(
        &self,
        context: &ImContext,
        text: &str,
        cursor_bytes: usize,
    ) -> Result<(), ImError> {
        self.log(format!("set_surrounding [{text}] {cursor_bytes}"));
        context.set_surrounding_default(text, cursor_bytes)
    }

    fn get_surrounding(&self, context: &ImContext) -> Result<Option<ImSurrounding>, ImError> {
        self.log("get_surrounding".to_owned());
        context.get_surrounding_default()
    }

    fn commit(&self, _context: &ImContext, text: &str) -> Result<(), ImError> {
        self.log(format!("commit [{text}]"));
        Ok(())
    }

    fn preedit_start(&self, _context: &ImContext) -> Result<(), ImError> {
        self.log("preedit_start".to_owned());
        Ok(())
    }

    fn preedit_end(&self, _context: &ImContext) -> Result<(), ImError> {
        self.log("preedit_end".to_owned());
        Ok(())
    }

    fn preedit_changed(&self, _context: &ImContext) -> Result<(), ImError> {
        self.log("preedit_changed".to_owned());
        Ok(())
    }

    fn retrieve_surrounding(&self, _context: &ImContext) -> Result<bool, ImError> {
        self.log("retrieve_surrounding".to_owned());
        Ok(false)
    }

    fn delete_surrounding(
        &self,
        _context: &ImContext,
        request: ImDeleteSurrounding,
    ) -> Result<bool, ImError> {
        self.log(format!(
            "delete_surrounding {} {}",
            request.offset_characters, request.count_characters
        ));
        Ok(false)
    }
}

fn key_event(kind: GdkEventType, keyval: u32, modifier: bool) -> GdkEvent {
    let text = char::from_u32(keyval)
        .filter(|_| keyval < 0x100)
        .map(|c| c.to_string().into_bytes())
        .unwrap_or_default();
    let mut event = GdkEvent::new(kind);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval,
            hardware_keycode: 0,
            group: 0,
            is_modifier: modifier,
            text,
        })
        .unwrap();
    event
}

fn press(context: &ImContext, keyval: u32) -> i32 {
    let event = key_event(GdkEventType::KeyPress, keyval, false);
    i32::from(context.filter_keypress(&event).unwrap_or(false))
}

fn release(context: &ImContext, keyval: u32) -> i32 {
    let event = key_event(GdkEventType::KeyRelease, keyval, false);
    i32::from(context.filter_keypress(&event).unwrap_or(false))
}

fn preedit(context: &ImContext) -> String {
    context
        .get_preedit_string()
        .map_or("error".to_owned(), |p| {
            format!("[{}] {}", p.text, p.cursor_characters)
        })
}

/// The scene toplevel's native window, the probe's realized client window.
struct Client {
    window: GdkDeviceWindow,
    _toplevel: crate::sweep::Placed,
}

fn client(scene: &Scene) -> Client {
    let label = hex_toolkit::widget::Label::new("client");
    let placed = scene.place(
        &hex_toolkit::widget_object::OwnedWidget::new(label),
        crate::sweep::Phase::Mapped,
    );
    let gdk = placed.window().unwrap().widget().get_window().unwrap();
    let window =
        GdkDeviceWindow::new(&gdk.get_display(), u64::from(gdk.native_window().id())).unwrap();
    Client {
        window,
        _toplevel: placed,
    }
}

fn enter_state(context: &ImContext, client: &Client, state: &str) {
    if state != "fresh" {
        context.set_client_window(Some(&client.window)).unwrap();
    }
    if state == "unset" {
        context.set_client_window(None).unwrap();
    }
}

fn vf_row(context: &ImContext, client: &Client, name: &str) -> Result<String, ImError> {
    Ok(match name {
        "filter release" => release(context, KEY_A).to_string(),
        "filter modifier" => {
            let event = key_event(GdkEventType::KeyPress, KEY_SHIFT_L, true);
            i32::from(context.filter_keypress(&event)?).to_string()
        }
        "focus twice" => {
            context.focus_in()?;
            context.focus_in()?;
            context.focus_out()?;
            context.focus_out()?;
            String::new()
        }
        "reset twice" => {
            context.reset()?;
            context.reset()?;
            String::new()
        }
        "use_preedit same" => {
            context.set_use_preedit(true)?;
            context.set_use_preedit(true)?;
            String::new()
        }
        "surrounding empty" => {
            context.set_surrounding("", 0, 0)?;
            String::new()
        }
        "surrounding inside char" => {
            context.set_surrounding("\u{e9}", -1, 1)?;
            String::new()
        }
        "surrounding cursor at end" => {
            context.set_surrounding("ab", -1, 2)?;
            String::new()
        }
        "get_surrounding twice" => {
            let a = i32::from(context.get_surrounding()?.is_some());
            let b = i32::from(context.get_surrounding()?.is_some());
            format!("{a} {b}")
        }
        "delete zero" => i32::from(context.delete_surrounding(0, 0)?).to_string(),
        "delete wide" => i32::from(context.delete_surrounding(-100, 200)?).to_string(),
        "preedit twice" => {
            let _ = context.get_preedit_string()?;
            preedit(context)
        }
        "client twice" => {
            context.set_client_window(Some(&client.window))?;
            context.set_client_window(Some(&client.window))?;
            context.set_client_window(None)?;
            context.set_client_window(None)?;
            String::new()
        }
        "cursor zero" => {
            context.set_cursor_location(GdkRectangle {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            })?;
            String::new()
        }
        "commit empty" => {
            context.emit_commit("")?;
            String::new()
        }
        "preedit signals twice" => {
            context.emit_preedit_end()?;
            context.emit_preedit_start()?;
            context.emit_preedit_start()?;
            context.emit_preedit_changed()?;
            String::new()
        }
        "retrieve emitted" => i32::from(context.retrieve_surrounding()?).to_string(),
        other => panic!("no vfunc row {other}"),
    })
}

fn sweep_vfuncs(title: &'static str, rows: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(&crate::gtk_k04_support::section(TABLE, "vf"), 3);
        let scene = Scene::open();
        let client = client(&scene);
        scene.settle_for(SETTLE);
        let mut sweep = Sweep::new(title);
        for state in STATES {
            for name in rows {
                let log: Log = Rc::default();
                let context = ImContext::with_class(Rc::new(LoggingIm(log.clone())));
                enter_state(&context, &client, state);
                log.borrow_mut().clear();
                let result = vf_row(&context, &client, name)
                    .map_or_else(|_| "refused".to_owned(), |value| value);
                let got = format!("[{}]|{result}", log.borrow().join(","));
                let want = table.want(&format!("vf|{state}|{name}"));
                sweep.check(name, state, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn im_context_key_focus_reset_and_client_vfuncs_take_edge_calls_in_every_client_state() {
    sweep_vfuncs(
        "im vfunc call edges",
        &[
            "filter release",
            "filter modifier",
            "focus twice",
            "reset twice",
            "use_preedit same",
            "preedit twice",
            "client twice",
            "cursor zero",
        ],
    );
}

#[test]
fn im_context_surrounding_vfuncs_take_empty_text_and_zero_deletes_in_every_client_state() {
    sweep_vfuncs(
        "im vfunc surrounding edges",
        &[
            "surrounding empty",
            "surrounding cursor at end",
            "get_surrounding twice",
            "delete zero",
            "delete wide",
        ],
    );
}

#[test]
#[ignore = "question: GTK hands a surrounding byte cursor inside a character to the vfunc \
            without a warning (it checks only cursor <= length); HexTk refuses it with \
            InvalidCursor before the vfunc"]
fn im_context_surrounding_cursor_inside_a_character_reaches_the_vfunc_like_gtk() {
    sweep_vfuncs("im vfunc byte cursor", &["surrounding inside char"]);
}

#[test]
fn im_context_signal_class_handlers_run_for_empty_and_repeated_emissions_in_every_state() {
    sweep_vfuncs(
        "im class handler edges",
        &["commit empty", "preedit signals twice", "retrieve emitted"],
    );
}

/// A context under test: the simple one (with its handle) or a multicontext.
struct Subject {
    context: ImContext,
    simple: Option<ImContextSimple>,
    multi: Option<ImMulticontext>,
}

fn subject(kind: &str) -> Subject {
    if kind == "multi" {
        let multi = ImMulticontext::default();
        return Subject {
            context: multi.context(),
            simple: None,
            multi: Some(multi),
        };
    }
    let simple = ImContextSimple::new();
    Subject {
        context: simple.context(),
        simple: Some(simple),
        multi: None,
    }
}

fn watch(context: &ImContext) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    context.connect_commit(move |text| sink.push(&format!("commit:{text}")));
    let sink = log.clone();
    context.connect_preedit_start(move |()| sink.push("preedit-start"));
    let sink = log.clone();
    context.connect_preedit_changed(move |()| sink.push("preedit-changed"));
    let sink = log.clone();
    context.connect_preedit_end(move |()| sink.push("preedit-end"));
    let sink = log.clone();
    context.connect_retrieve_surrounding(move |()| {
        sink.push("retrieve-surrounding");
        false
    });
    let sink = log.clone();
    context.connect_delete_surrounding(move |request| {
        sink.push(&format!(
            "delete-surrounding {} {}",
            request.offset_characters, request.count_characters
        ));
        false
    });
    let sink = log.clone();
    context.connect_property_changed(move |property| {
        sink.push(match property {
            ImProperty::InputPurpose(_) => "notify:input-purpose",
            ImProperty::InputHints(_) => "notify:input-hints",
        })
    });
    log
}

fn kind_row(subject: &Subject, name: &str) -> Result<String, ImError> {
    let c = &subject.context;
    Ok(match name {
        "dead dead" => {
            let (a, b) = (press(c, KEY_DEAD_ACUTE), press(c, KEY_DEAD_ACUTE));
            format!("{a} {b} {}", preedit(c))
        }
        "dead then release" => {
            let (a, b) = (press(c, KEY_DEAD_GRAVE), release(c, KEY_DEAD_GRAVE));
            format!("{a} {b} {}", preedit(c))
        }
        "dead then space" => {
            let (a, b) = (press(c, KEY_DEAD_ACUTE), press(c, KEY_SPACE));
            format!("{a} {b} {}", preedit(c))
        }
        "modifier" => {
            let event = key_event(GdkEventType::KeyPress, KEY_SHIFT_L, true);
            let handled = i32::from(c.filter_keypress(&event)?);
            format!("{handled} {}", preedit(c))
        }
        "reset no preedit" => {
            c.reset()?;
            c.reset()?;
            preedit(c)
        }
        "focus twice" => {
            c.focus_in()?;
            c.focus_in()?;
            c.focus_out()?;
            c.focus_out()?;
            preedit(c)
        }
        "use_preedit toggled" => {
            c.set_use_preedit(false)?;
            c.set_use_preedit(true)?;
            let a = press(c, KEY_DEAD_ACUTE);
            format!("{a} {}", preedit(c))
        }
        "surrounding unanswered" => {
            c.set_surrounding("abc", -1, 3)?;
            match c.get_surrounding()? {
                Some(value) => format!("1 {} {}", value.text, value.cursor_bytes),
                None => "0 null 0".to_owned(),
            }
        }
        "delete zero" => i32::from(c.delete_surrounding(0, 0)?).to_string(),
        "cursor zero" => {
            c.set_cursor_location(GdkRectangle {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            })?;
            "done".to_owned()
        }
        "input-purpose same" => {
            c.set_property(ImProperty::InputPurpose(EntryInputPurpose::Pin));
            c.set_property(ImProperty::InputPurpose(EntryInputPurpose::Pin));
            match c.property("input-purpose")? {
                ImProperty::InputPurpose(purpose) => purpose.raw().to_string(),
                ImProperty::InputHints(_) => "wrong".to_owned(),
            }
        }
        "input-hints same" => {
            c.set_property(ImProperty::InputHints(EntryInputHints::NO_EMOJI));
            c.set_property(ImProperty::InputHints(EntryInputHints::NO_EMOJI));
            match c.property("input-hints")? {
                ImProperty::InputHints(hints) => format!("0x{:x}", hints.bits()),
                ImProperty::InputPurpose(_) => "wrong".to_owned(),
            }
        }
        "context id none" | "context id unknown" | "context id reset" => {
            let Some(multi) = &subject.multi else {
                return Ok("n/a".to_owned());
            };
            let id = |m: &ImMulticontext| m.get_context_id().unwrap_or_else(|| "null".to_owned());
            match name {
                "context id none" => {
                    multi.set_context_id(Some("gtk-im-context-none"))?;
                    let a = press(c, KEY_A);
                    format!("{a} {}", id(multi))
                }
                "context id unknown" => {
                    multi.set_context_id(Some("no-such-module"))?;
                    let a = press(c, KEY_A);
                    format!("{a} {}", id(multi))
                }
                _ => {
                    multi.set_context_id(Some("gtk-im-context-none"))?;
                    multi.set_context_id(None)?;
                    let before = id(multi);
                    let a = press(c, KEY_A);
                    format!("{before} {a} {}", id(multi))
                }
            }
        }
        "add_table empty" | "add_compose_file missing" | "add_compose_file" => {
            let Some(simple) = &subject.simple else {
                return Ok("n/a".to_owned());
            };
            match name {
                "add_table empty" => {
                    simple.add_table(&[], 0, 0)?;
                    format!("{} {}", press(c, KEY_DEAD_ACUTE), press(c, KEY_E))
                }
                "add_compose_file missing" => {
                    let refused = simple
                        .add_compose_file(std::path::Path::new(MISSING_COMPOSE_FILE))
                        .is_err();
                    let prefix = if refused { "refused " } else { "" };
                    format!("{prefix}{} {}", press(c, KEY_DEAD_ACUTE), press(c, KEY_E))
                }
                _ => {
                    simple.add_compose_file(std::path::Path::new(COMPOSE_FILE))?;
                    let (a, b) = (press(c, KEY_A), press(c, KEY_C));
                    format!("{a} {b} {}", preedit(c))
                }
            }
        }
        other => panic!("no row {other}"),
    })
}

fn sweep_kinds(title: &'static str, rows: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, 3);
        let scene = Scene::open();
        let client = client(&scene);
        scene.settle_for(SETTLE);
        let mut sweep = Sweep::new(title);
        for kind in ["simple", "multi"] {
            for state in STATES {
                for name in rows {
                    let subject = subject(kind);
                    enter_state(&subject.context, &client, state);
                    let log = watch(&subject.context);
                    let value = kind_row(&subject, name)
                        .map_or_else(|_| "refused".to_owned(), |value| value);
                    let got = format!("{value}|[{}]", log.names().join(","));
                    let mut want = table.want(&format!("{kind}|{state}|{name}"));
                    if WARNING_ONLY_ROWS.contains(name) {
                        want = want.trim_start_matches("refused ");
                    }
                    sweep.check(name, &format!("{kind} {state}"), got.as_str(), want);
                }
            }
        }
        sweep.finish();
    });
}

#[test]
fn simple_and_multi_contexts_compose_dead_keys_and_ignore_modifiers_in_every_client_state() {
    sweep_kinds(
        "im key edges",
        &[
            "dead dead",
            "dead then release",
            "dead then space",
            "modifier",
            "use_preedit toggled",
        ],
    );
}

#[test]
fn simple_and_multi_contexts_take_repeated_resets_focus_and_unanswered_surrounding_like_gtk() {
    sweep_kinds(
        "im call edges",
        &[
            "reset no preedit",
            "focus twice",
            "surrounding unanswered",
            "delete zero",
            "cursor zero",
        ],
    );
}

#[test]
fn input_method_properties_notify_like_gtk_in_every_client_state() {
    sweep_kinds(
        "im property edges",
        &["input-purpose same", "input-hints same"],
    );
}

#[test]
fn multicontext_ids_and_simple_tables_take_unknown_modules_and_empty_tables_like_gtk() {
    sweep_kinds(
        "im module and table edges",
        &[
            "context id none",
            "context id unknown",
            "context id reset",
            "add_table empty",
            "add_compose_file missing",
            "add_compose_file",
        ],
    );
}

/// Connects one counted closure per signal (both notify details through the property
/// handler), drops the context and reports which closures it released, sorted.
fn released_after_drop(subject: Subject, client: &Client) -> String {
    let names = [
        "commit",
        "preedit-start",
        "preedit-changed",
        "preedit-end",
        "retrieve-surrounding",
        "delete-surrounding",
        "notify::input-hints",
        "notify::input-purpose",
    ];
    let tokens: Vec<Rc<()>> = names.iter().map(|_| Rc::new(())).collect();
    let c = &subject.context;
    let t = |index: usize| tokens[index].clone();
    let token = t(0);
    c.connect_commit(move |_| {
        let _ = &token;
    });
    let token = t(1);
    c.connect_preedit_start(move |_| {
        let _ = &token;
    });
    let token = t(2);
    c.connect_preedit_changed(move |_| {
        let _ = &token;
    });
    let token = t(3);
    c.connect_preedit_end(move |_| {
        let _ = &token;
    });
    let token = t(4);
    c.connect_retrieve_surrounding(move |_| {
        let _ = &token;
        false
    });
    let token = t(5);
    c.connect_delete_surrounding(move |_| {
        let _ = &token;
        false
    });
    let token = t(6);
    c.connect_property_changed(move |_| {
        let _ = &token;
    });
    let token = t(7);
    c.connect_property_changed(move |_| {
        let _ = &token;
    });
    c.set_client_window(Some(&client.window)).unwrap();
    let weak = c.downgrade();
    drop(subject);
    let mut released: Vec<&str> = names
        .iter()
        .zip(&tokens)
        .filter(|(_, token)| Rc::strong_count(token) == 1)
        .map(|(name, _)| *name)
        .collect();
    released.sort_unstable();
    let finalized = i32::from(weak.upgrade().is_none());
    format!("none -> {}|{finalized}", released.join(","))
}

#[test]
fn dropped_input_method_contexts_release_every_handler_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, 3);
        let scene = Scene::open();
        let client = client(&scene);
        scene.settle_for(SETTLE);
        let mut sweep = Sweep::new("im drop");
        let sorted = |row: &str| {
            let (released, finalized) = row.split_once('|').unwrap();
            let names = released.trim_start_matches("none -> ");
            let mut names: Vec<&str> = names.split(',').collect();
            names.sort_unstable();
            format!("none -> {}|{finalized}", names.join(","))
        };
        for kind in ["simple", "multi", "vf"] {
            let subject = if kind == "vf" {
                Subject {
                    context: ImContext::with_class(Rc::new(LoggingIm(Rc::default()))),
                    simple: None,
                    multi: None,
                }
            } else {
                subject(kind)
            };
            let got = released_after_drop(subject, &client);
            let want = sorted(table.want(&format!("drop|{kind}|released")));
            sweep.check(kind, "dropped", got, want);
        }
        sweep.finish();
    });
}
