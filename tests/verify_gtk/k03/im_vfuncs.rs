//! Module: hex_toolkit.tests.verify_gtk.k03.im_vfuncs
//! Purpose: Prove which GtkIMContext vfuncs and signal class handlers each public call runs,
//! with their arguments, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A logging ImContextClass on a fresh ImContext keeps the base defaults, as the
//! C probe's subclass chains up (probes/im_vfuncs.out from V/probes/gtk-k03/im_vfuncs.c).
//! Guarded inputs (a surrounding cursor past the text) reach no vfunc in either toolkit.

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::GdkRectangle;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::im_context::{
    ImContext, ImContextClass, ImDeleteSurrounding, ImError, ImPreedit, ImSurrounding,
};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/im_vfuncs.out");
const KEY_FIELDS: usize = 2;
const KEY_A: u32 = 0x61;

struct LoggingIm(Rc<RefCell<Vec<String>>>);

impl LoggingIm {
    fn log(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }
}

impl ImContextClass for LoggingIm {
    fn set_client_window(
        &self,
        _context: &ImContext,
        window: Option<&hex_toolkit::gdk_device::GdkDeviceWindow>,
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
        self.log(format!("set_surrounding {text} {cursor_bytes}"));
        context.set_surrounding_default(text, cursor_bytes)
    }

    fn get_surrounding(&self, context: &ImContext) -> Result<Option<ImSurrounding>, ImError> {
        self.log("get_surrounding".to_owned());
        context.get_surrounding_default()
    }

    fn commit(&self, _context: &ImContext, text: &str) -> Result<(), ImError> {
        self.log(format!("commit {text}"));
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

fn key_a() -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: 0,
            keyval: KEY_A,
            hardware_keycode: 0,
            group: 0,
            is_modifier: false,
            text: b"a".to_vec(),
        })
        .unwrap();
    event
}

type Call = fn(&ImContext) -> String;

fn calls() -> Vec<(&'static str, Call)> {
    vec![
        ("get_preedit_string", |c| {
            c.get_preedit_string().map_or("error".to_owned(), |p| {
                format!("[{}] {}", p.text, p.cursor_characters)
            })
        }),
        ("filter_keypress", |c| {
            i32::from(c.filter_keypress(&key_a()).unwrap_or(false)).to_string()
        }),
        ("focus_in", |c| {
            let _ = c.focus_in();
            "done".to_owned()
        }),
        ("focus_out", |c| {
            let _ = c.focus_out();
            "done".to_owned()
        }),
        ("reset", |c| {
            let _ = c.reset();
            "done".to_owned()
        }),
        ("set_cursor_location", |c| {
            let _ = c.set_cursor_location(GdkRectangle {
                x: 1,
                y: 2,
                width: 3,
                height: 4,
            });
            "done".to_owned()
        }),
        ("set_cursor_location negative", |c| {
            let _ = c.set_cursor_location(GdkRectangle {
                x: -5,
                y: -6,
                width: -1,
                height: -2,
            });
            "done".to_owned()
        }),
        ("set_use_preedit", |c| {
            let _ = c.set_use_preedit(false);
            "done".to_owned()
        }),
        ("set_surrounding", |c| {
            let _ = c.set_surrounding("hello", -1, 2);
            "done".to_owned()
        }),
        ("set_surrounding length", |c| {
            let _ = c.set_surrounding("hello", 3, 1);
            "done".to_owned()
        }),
        ("set_surrounding far cursor", |c| {
            let _ = c.set_surrounding("hello", -1, 9);
            "done".to_owned()
        }),
        ("get_surrounding", |c| {
            i32::from(matches!(c.get_surrounding(), Ok(Some(_)))).to_string()
        }),
        ("delete_surrounding", |c| {
            i32::from(c.delete_surrounding(-1, 2).unwrap_or(false)).to_string()
        }),
        ("commit", |c| {
            let _ = c.emit_commit("x");
            "done".to_owned()
        }),
        ("preedit signals", |c| {
            let _ = c.emit_preedit_start();
            let _ = c.emit_preedit_changed();
            let _ = c.emit_preedit_end();
            "done".to_owned()
        }),
        ("set_client_window", |c| {
            let _ = c.set_client_window(None);
            "done".to_owned()
        }),
    ]
}

#[test]
fn input_method_vfuncs_run_for_their_public_calls_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("input method vfuncs");
        for (name, call) in calls() {
            let log: Rc<RefCell<Vec<String>>> = Rc::default();
            let context = ImContext::with_class(Rc::new(LoggingIm(log.clone())));
            let result = call(&context);
            let got = format!("[{}]|{result}", log.borrow().join(","));
            sweep.check(name, "im", got.as_str(), table.want(&format!("im|{name}")));
        }
        sweep.finish();
    });
}
