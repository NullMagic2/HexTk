//! Module: hex_toolkit.tests.verify_v09_entry.native
//! Purpose: Drive real XTEST key events into a realized, focused Entry under Xvfb.
//! Created: 2026-11-13
//! Architecture: A per-test runtime opens the Xvfb display through GtkInitialization (which
//! reads the XAUTHORITY cookie and installs the GDK event handler), maps a toplevel Window
//! holding one Entry, focuses it and types with xdotool. Native events reach the Entry only
//! through the display's event source: tests just iterate or run the main context.

use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::entry::Entry;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::x11::X11FocusTime;
use std::future::Future;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

/// Upper bound for one native round trip or one settle loop.
const NATIVE_DEADLINE: Duration = Duration::from_secs(10);
const PUMP_STEP: Duration = Duration::from_millis(5);
/// Debug widget trees can exceed the 2 MiB default test stack.
const SCENARIO_STACK_BYTES: usize = 8 * 1024 * 1024;
/// X core modifier bits of held keyboard modifiers with the xdotool key that sets each: Shift,
/// Control, Mod1 (Alt) and Mod4 (Super). Lock and NumLock latch and are left alone.
const HELD_MODIFIER_KEYS: [(u32, &str); 4] = [
    (1, "shift"),
    (1 << 2, "ctrl"),
    (1 << 3, "alt"),
    (1 << 6, "super"),
];

struct ThreadWake(std::thread::Thread);

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls the future, iterating the main context between polls; panics after the deadline.
fn block_on<F: Future>(context: Option<&MainContext>, future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWake(std::thread::current())));
    let mut task = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    let start = Instant::now();
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut task) {
            return value;
        }
        if let Some(context) = context {
            let _ = context.iteration();
        }
        assert!(start.elapsed() < NATIVE_DEADLINE, "native wait timed out");
        std::thread::park_timeout(PUMP_STEP);
    }
}

/// Runs a scenario on a thread with a larger stack and propagates its panic.
fn on_scenario_stack(scenario: impl FnOnce() + Send + 'static) {
    let handle = std::thread::Builder::new()
        .stack_size(SCENARIO_STACK_BYTES)
        .spawn(scenario)
        .expect("spawn scenario thread");
    if let Err(panic) = handle.join() {
        std::panic::resume_unwind(panic);
    }
}

/// Runs xdotool (XTEST) against the xvfb-run display and asserts it succeeded.
fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

/// Opens the xvfb-run display through gtk_init on a fresh runtime; the initialization keeps
/// display services bound while it lives.
fn open_display() -> (ApplicationRuntime, GtkInitialization) {
    let runtime = ApplicationRuntime::default();
    let init = GtkInitialization::new(&runtime);
    let mut arguments = vec![String::from("verify_v09_entry")];
    assert!(
        block_on(None, init.init_check(&mut arguments)),
        "Xvfb display must open"
    );
    (runtime, init)
}

/// Iterates the runtime context until the condition holds; false when the deadline passes
/// first. Native events arrive only through the display's event source.
fn settle_until(runtime: &ApplicationRuntime, mut condition: impl FnMut() -> bool) -> bool {
    let context = runtime.context();
    let start = Instant::now();
    while start.elapsed() < NATIVE_DEADLINE {
        if condition() {
            return true;
        }
        let _ = context.iteration();
        std::thread::sleep(PUMP_STEP);
    }
    condition()
}

/// A mapped toplevel with one focused Entry; the initialization keeps display services bound.
struct EntryWindow {
    runtime: ApplicationRuntime,
    _init: GtkInitialization,
    window: Window,
    entry: Entry,
}

impl EntryWindow {
    fn open(text: &str) -> Self {
        let (runtime, init) = open_display();
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        let entry = Entry::new(text).unwrap();
        window
            .set_child(Some(&OwnedWidget::new(entry.clone())))
            .unwrap();
        entry.widget().show().unwrap();
        window.widget().show().unwrap();
        let fixture = Self {
            runtime,
            _init: init,
            window,
            entry,
        };
        assert!(
            fixture.settle_until(|| fixture.window.widget().get_mapped()),
            "toplevel maps"
        );
        assert!(fixture.entry.widget().get_realized(), "entry realizes");
        let native = fixture.window.widget().get_window().expect("native window");
        let context = fixture.runtime.context();
        block_on(Some(&context), native.focus(X11FocusTime::current_time())).unwrap();
        fixture.entry.widget().grab_focus().unwrap();
        assert!(
            fixture.settle_until(|| fixture.entry.widget().has_focus()),
            "entry gains keyboard focus"
        );
        fixture
    }

    fn settle_until(&self, condition: impl FnMut() -> bool) -> bool {
        settle_until(&self.runtime, condition)
    }

    fn text(&self) -> String {
        self.entry.get_text().unwrap()
    }

    fn cursor(&self) -> usize {
        self.entry.editable().get_position()
    }

    /// Selection as (anchor, cursor), equal when nothing is selected.
    fn endpoints(&self) -> (usize, usize) {
        let bounds = self.entry.editable().get_selection_bounds();
        (bounds.anchor, bounds.cursor)
    }

    /// Presses xdotool key chords with held keyboard modifiers lifted around them; held
    /// pointer buttons stay down (xdotool --clearmodifiers lifts them too).
    fn keys(&self, chords: &[&str]) {
        let toplevel = self.window.widget();
        let native = toplevel.get_window().expect("native window");
        let pointer = toplevel
            .get_display()
            .unwrap()
            .native_display()
            .expect("native display")
            .get_default_seat()
            .expect("default seat")
            .get_pointer()
            .expect("master pointer");
        let context = self.runtime.context();
        let state =
            block_on(Some(&context), pointer.query_state(&native)).expect("pointer query succeeds");
        let held: Vec<&str> = HELD_MODIFIER_KEYS
            .iter()
            .filter(|(mask, _)| state.modifiers & mask != 0)
            .map(|(_, key)| *key)
            .collect();
        for key in &held {
            xdotool(&["keyup", key]);
        }
        let mut arguments = vec!["key"];
        arguments.extend_from_slice(chords);
        xdotool(&arguments);
        for key in held.iter().rev() {
            xdotool(&["keydown", key]);
        }
    }

    /// Presses one xdotool key chord and waits until the Entry reaches the expected state.
    fn key_until(&self, chord: &str, mut reached: impl FnMut(&Self) -> bool) {
        self.keys(&[chord]);
        assert!(
            self.settle_until(|| reached(self)),
            "after {chord}: text {:?}, endpoints {:?}",
            self.text(),
            self.endpoints()
        );
    }

    /// Types text through XTEST and waits until the Entry holds the expected text.
    fn type_until(&self, typed: &str, expected: &str) {
        xdotool(&["type", "--delay", "20", typed]);
        assert!(
            self.settle_until(|| self.text() == expected),
            "after typing {typed:?}: text {:?}",
            self.text()
        );
    }

    /// Moves to the expected cursor with the given chord.
    fn move_to(&self, chord: &str, cursor: usize) {
        self.key_until(chord, |fixture| fixture.endpoints() == (cursor, cursor));
    }
}

impl Drop for EntryWindow {
    fn drop(&mut self) {
        self.window.widget().destroy();
    }
}

mod v09_native {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn typed_keys_insert_at_cursor_through_insert_text() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("");
            let inserted = Rc::new(RefCell::new(Vec::new()));
            let seen = inserted.clone();
            fixture
                .entry
                .editable()
                .connect_insert_text(move |request| {
                    seen.borrow_mut()
                        .push((request.text.clone(), request.position.get()));
                    false
                });
            fixture.type_until("hello", "hello");
            assert_eq!(fixture.endpoints(), (5, 5));
            assert_eq!(
                inserted.borrow().as_slice(),
                [
                    ("h".to_owned(), 0),
                    ("e".to_owned(), 1),
                    ("l".to_owned(), 2),
                    ("l".to_owned(), 3),
                    ("o".to_owned(), 4),
                ]
            );
            fixture.move_to("Home", 0);
            fixture.type_until("A B", "A Bhello");
            assert_eq!(fixture.cursor(), 3);
        });
    }

    #[test]
    fn backspace_delete_and_word_deletion_keys() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("one two three");
            let deleted = Rc::new(RefCell::new(Vec::new()));
            let seen = deleted.clone();
            fixture
                .entry
                .editable()
                .connect_delete_text(move |request| {
                    seen.borrow_mut().push((request.start, request.end));
                    false
                });
            fixture.entry.editable().set_position(Some(5));
            fixture.key_until("BackSpace", |f| f.text() == "one wo three");
            assert_eq!(fixture.cursor(), 4);
            fixture.key_until("Delete", |f| f.text() == "one o three");
            assert_eq!(fixture.cursor(), 4);
            fixture.move_to("End", 11);
            // Ctrl+BackSpace deletes back to the previous word start.
            fixture.key_until("ctrl+BackSpace", |f| f.text() == "one o ");
            assert_eq!(fixture.cursor(), 6);
            fixture.move_to("Home", 0);
            // Ctrl+Delete deletes forward to the next word end.
            fixture.key_until("ctrl+Delete", |f| f.text() == " o ");
            assert_eq!(fixture.cursor(), 0);
            assert_eq!(
                deleted.borrow().as_slice(),
                [(4, Some(5)), (4, Some(5)), (6, Some(11)), (0, Some(3))]
            );
            // BackSpace at the start and Delete at the end change nothing.
            xdotool(&["key", "BackSpace"]);
            fixture.move_to("End", 3);
            xdotool(&["key", "Delete"]);
            fixture.type_until("z", " o z");
        });
    }

    #[test]
    fn arrow_home_end_and_word_movement_keys() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("one two three");
            fixture.move_to("Home", 0);
            fixture.move_to("Right", 1);
            fixture.move_to("ctrl+Right", 3);
            fixture.move_to("ctrl+Right", 7);
            fixture.move_to("ctrl+Left", 4);
            fixture.move_to("ctrl+Left", 0);
            fixture.move_to("End", 13);
            fixture.move_to("Left", 12);
            fixture.move_to("ctrl+End", 13);
            fixture.move_to("ctrl+Home", 0);
            fixture.move_to("KP_End", 13);
            assert_eq!(fixture.text(), "one two three");
        });
    }

    #[test]
    fn shift_selection_select_all_and_replacement_typing() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("one two three");
            fixture.move_to("Home", 0);
            fixture.key_until("shift+ctrl+Right", |f| f.endpoints() == (0, 3));
            fixture.key_until("shift+Right", |f| f.endpoints() == (0, 4));
            // Unextended Left collapses a selection to its left edge.
            fixture.move_to("Left", 0);
            fixture.move_to("End", 13);
            fixture.key_until("shift+Home", |f| f.endpoints() == (13, 0));
            fixture.key_until("ctrl+a", |f| f.endpoints() == (0, 13));
            fixture.type_until("x", "x");
            assert_eq!(fixture.endpoints(), (1, 1));
        });
    }

    #[test]
    fn clipboard_keys_copy_cut_and_paste_through_x_selection() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("alpha beta");
            fixture.move_to("Home", 0);
            fixture.key_until("shift+ctrl+Right", |f| f.endpoints() == (0, 5));
            xdotool(&["key", "ctrl+c"]);
            fixture.move_to("End", 10);
            fixture.key_until("ctrl+v", |f| f.text() == "alpha betaalpha");
            assert_eq!(fixture.cursor(), 15);
            // "betaalpha" is one word, so the extension stops at its start.
            fixture.key_until("shift+ctrl+Left", |f| f.endpoints() == (15, 6));
            fixture.keys(&["shift+Right", "shift+Right", "shift+Right"]);
            fixture.key_until("shift+Right", |f| f.endpoints() == (15, 10));
            fixture.key_until("ctrl+x", |f| f.text() == "alpha beta");
            assert_eq!(fixture.endpoints(), (10, 10));
            fixture.move_to("Home", 0);
            fixture.key_until("ctrl+v", |f| f.text() == "alphaalpha beta");
            assert_eq!(fixture.cursor(), 5);
        });
    }

    #[test]
    fn insert_key_toggles_overwrite_for_typed_characters() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("abc");
            assert!(!fixture.entry.overwrite_mode());
            fixture.move_to("Home", 0);
            fixture.key_until("Insert", |f| f.entry.overwrite_mode());
            fixture.type_until("X", "Xbc");
            assert_eq!(fixture.cursor(), 1);
            fixture.move_to("End", 3);
            // At the end overwrite has nothing to replace and inserts.
            fixture.type_until("Y", "XbcY");
            fixture.key_until("Insert", |f| !f.entry.overwrite_mode());
            fixture.move_to("Home", 0);
            fixture.type_until("Z", "ZXbcY");
        });
    }

    #[test]
    fn max_length_truncates_typed_text() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("");
            fixture.entry.set_max_length(3).unwrap();
            assert_eq!(fixture.entry.get_max_length().unwrap(), 3);
            fixture.type_until("abcdef", "abc");
            assert_eq!(fixture.cursor(), 3);
            // Keys are handled in order, so once Home lands the extra letters were dropped.
            fixture.move_to("Home", 0);
            assert_eq!(fixture.text(), "abc");
            fixture.move_to("End", 3);
            fixture.key_until("BackSpace", |f| f.text() == "ab");
            fixture.type_until("yz", "aby");
        });
    }

    #[test]
    fn password_mode_masks_typing_and_word_moves_reach_ends() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("");
            fixture.entry.set_visibility(false);
            fixture.type_until("pw d", "pw d");
            let mask = fixture.entry.get_invisible_char();
            assert_eq!(fixture.entry.display_text(), mask.to_string().repeat(4));
            // Obscured text has no words: word movement and deletion span the whole text.
            fixture.move_to("ctrl+Left", 0);
            fixture.move_to("ctrl+Right", 4);
            fixture.key_until("ctrl+BackSpace", |f| f.text().is_empty());
            assert_eq!(fixture.entry.display_text(), "");
        });
    }

    #[test]
    fn read_only_entry_ignores_typing_but_moves_cursor() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("fixed");
            fixture.entry.editable().set_editable(false);
            fixture.move_to("Home", 0);
            xdotool(&["type", "--delay", "20", "abc"]);
            xdotool(&["key", "Delete", "BackSpace"]);
            fixture.move_to("End", 5);
            assert_eq!(fixture.text(), "fixed");
            fixture.entry.editable().set_editable(true);
            fixture.type_until("!", "fixed!");
        });
    }
}

/// GDK's event source with gtk_init's handler: native input reaches widgets while the main
/// context iterates or runs, with no caller-side queue draining.
mod v09_event_source {
    use super::*;
    use hex_toolkit::gdk_event::GdkEventType;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    /// The helper thread types after the main thread is already blocked in its iteration.
    const TYPING_DELAY: Duration = Duration::from_millis(200);
    /// A root position far from the toplevel, which maps at the origin with no window manager.
    const OUTSIDE_POINT: (&str, &str) = ("900", "900");

    #[test]
    fn typed_text_arrives_by_context_iteration_alone() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("");
            xdotool(&["type", "--delay", "20", "abc"]);
            // The keys wait on the server: nothing has run on this thread since xdotool.
            assert_eq!(fixture.text(), "");
            let context = fixture.runtime.context();
            let start = Instant::now();
            while fixture.text() != "abc" && start.elapsed() < NATIVE_DEADLINE {
                let _ = context.iteration();
                std::thread::sleep(PUMP_STEP);
            }
            assert_eq!(fixture.text(), "abc");
            assert_eq!(fixture.endpoints(), (3, 3));
        });
    }

    #[test]
    fn main_loop_delivers_typed_keys_until_a_handler_quits() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("");
            let main_loop = MainLoop::new(fixture.runtime.context());
            // The main level seen by the handler that observed the expected text.
            let reached = Rc::new(Cell::new(None));
            let (flag, quit) = (reached.clone(), main_loop.downgrade());
            let handler = fixture
                .entry
                .editable()
                .connect_text_changed(move |snapshot| {
                    let main_loop = quit.upgrade().filter(|_| snapshot.text == "typed");
                    if let Some(main_loop) = main_loop {
                        flag.set(Some(main_loop.main_level()));
                        main_loop.main_quit();
                    }
                });
            let quit = main_loop.downgrade();
            let deadline = u64::try_from(NATIVE_DEADLINE.as_millis()).unwrap();
            main_loop
                .timeout_add(deadline, move || {
                    if let Some(main_loop) = quit.upgrade() {
                        main_loop.main_quit();
                    }
                    false
                })
                .unwrap();
            xdotool(&["type", "--delay", "20", "typed"]);
            main_loop.main().unwrap();
            fixture.entry.editable().disconnect_text_changed(handler);
            assert_eq!(reached.get(), Some(1), "text {:?}", fixture.text());
            assert_eq!(fixture.text(), "typed");
            assert_eq!(main_loop.main_level(), 0);
        });
    }

    #[test]
    fn blocking_main_iteration_wakes_on_native_input() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("");
            let main_loop = MainLoop::new(fixture.runtime.context());
            let handle = main_loop.handle();
            let (finished, finish) = std::sync::mpsc::channel::<()>();
            let typist = std::thread::spawn(move || {
                std::thread::sleep(TYPING_DELAY);
                xdotool(&["type", "--delay", "20", "ok"]);
                // Only a broken event source needs this wake; it keeps the test from hanging.
                if finish.recv_timeout(NATIVE_DEADLINE).is_err() {
                    let _ = handle.idle_add(|| false);
                }
            });
            let start = Instant::now();
            while fixture.text() != "ok" && start.elapsed() < NATIVE_DEADLINE {
                main_loop.main_iteration().unwrap();
            }
            let elapsed = start.elapsed();
            let _ = finished.send(());
            typist.join().unwrap();
            assert_eq!(fixture.text(), "ok");
            assert!(elapsed < NATIVE_DEADLINE, "woken only by the fallback");
        });
    }

    #[test]
    fn pointer_crossing_reaches_the_toplevel_through_the_event_source() {
        on_scenario_stack(|| {
            let fixture = EntryWindow::open("");
            let seen = Rc::new(RefCell::new(Vec::new()));
            let record = seen.clone();
            let toplevel = fixture.window.widget();
            let handler = toplevel
                .connect_event(move |event| {
                    record.borrow_mut().push(event.event.get_event_type());
                    false
                })
                .unwrap();
            let native = toplevel.get_window().expect("native window");
            let window = native.native_window().id().to_string();
            let (x, y) = OUTSIDE_POINT;
            xdotool(&["mousemove", x, y]);
            xdotool(&["mousemove", "--window", &window, "0", "0"]);
            let entered = || seen.borrow().contains(&GdkEventType::EnterNotify);
            assert!(
                fixture.settle_until(entered),
                "events at the toplevel: {:?}",
                seen.borrow()
            );
            toplevel.disconnect_event(handler);
        });
    }
}

/// Toplevel size allocation of a shown Window with a Box holding an Entry and a Label.
#[path = "layout.rs"]
mod v09_layout;

/// Pointer clicks routed by the event window's user data to Buttons and windowed widgets.
#[path = "clicks.rs"]
mod v09_clicks;

/// gtk_window_present of the mapped toplevel, once: GTK focuses a presented shown window
/// directly without a window manager, while a show alone never activates (gtk-k06 Step 0).
fn presented_active(
    context: &hex_toolkit::context::MainContext,
    window: &Window,
    presented: &std::cell::Cell<bool>,
) -> bool {
    if !presented.get() && window.widget().get_mapped() {
        if let Some(adapter) = window.native_adapter() {
            presented.set(true);
            let _ = context.wait_future(adapter.present(), NATIVE_DEADLINE);
        }
    }
    window.is_active()
}
