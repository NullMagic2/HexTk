//! Module: hex_toolkit.tests.verify_hex.h06.window
//! Purpose: Prove Window composition, title and policy histories, chrome geometry, defaults,
//! focus and the native X properties a realized toplevel publishes on Xvfb.
//! Created: 2026-11-18
//! Architecture: Local tests drive Window and HeaderBar through public setters with typed
//! WindowChange observers. The native test opens the xvfb-run display through gtk_init_check
//! and reads the toplevel's properties from a second X client (hex_h03_support).

use crate::hex_h03_support::{atom, connect, read_property};
use crate::hex_h06_support::Log;
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::header_bar::HeaderBar;
use hex_toolkit::toolkit_init::GtkInitialization;
use hex_toolkit::widget::{Button, Label, WidgetError};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowChangeKind, WindowDefaultTarget, WindowError, WindowSlot};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_secs(5);
const STEP: Duration = Duration::from_millis(5);
const TITLE_LIMIT: usize = 16_384;
const MOTIF_FUNCTIONS_FLAG: u32 = 1;
const MOTIF_ALL_EXCEPT_CLOSE: u32 = 1 | (1 << 5);
const INPUT_HINT_FLAG: u32 = 1;
const MIN_SIZE_FLAG: u32 = 1 << 4;
const MAX_SIZE_FLAG: u32 = 1 << 5;
const DEFAULT_WIDTH: i32 = 160;
const DEFAULT_HEIGHT: i32 = 90;

fn kinds(window: &Window) -> Rc<RefCell<Vec<WindowChangeKind>>> {
    let kinds = Rc::new(RefCell::new(Vec::new()));
    let sink = kinds.clone();
    window.connect_changed(move |change| sink.borrow_mut().push(change.kind));
    kinds
}

fn label(text: &str) -> (Label, OwnedWidget) {
    let label = Label::new(text);
    label.widget().set_visible(true).unwrap();
    let owned = OwnedWidget::new(label.clone());
    (label, owned)
}

fn header(title: Option<&str>) -> (HeaderBar, OwnedWidget) {
    let bar = HeaderBar::new().unwrap();
    bar.set_title(title).unwrap();
    bar.widget().set_visible(true).unwrap();
    let owned = OwnedWidget::new(bar.clone());
    (bar, owned)
}

/// A realized toplevel on the xvfb-run display; dropping it destroys the window.
struct NativeWindow {
    runtime: ApplicationRuntime,
    _init: GtkInitialization,
    window: Window,
}

impl NativeWindow {
    fn open() -> Self {
        let runtime = ApplicationRuntime::default();
        let init = GtkInitialization::new(&runtime);
        let mut arguments = vec!["hex-h06-window".to_owned()];
        let opened = runtime
            .context()
            .wait_future(init.init_check(&mut arguments), SETTLE)
            .expect("gtk_init_check finishes");
        assert!(opened, "Xvfb display must open");
        let window = Window::with_environment(&runtime.window_environment()).unwrap();
        Self {
            runtime,
            _init: init,
            window,
        }
    }

    fn settle_until(&self, mut condition: impl FnMut() -> bool) -> bool {
        let context = self.runtime.context();
        let start = Instant::now();
        while start.elapsed() < SETTLE {
            if condition() {
                return true;
            }
            let _ = context.iteration();
            std::thread::sleep(STEP);
        }
        condition()
    }

    fn native_id(&self) -> u32 {
        self.window
            .widget()
            .get_window()
            .expect("realized native window")
            .native_window()
            .id()
    }
}

impl Drop for NativeWindow {
    fn drop(&mut self) {
        self.window.widget().destroy();
    }
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes(word.try_into().unwrap()))
        .collect()
}

#[test]
fn realized_windows_publish_title_focus_close_and_size_policies_to_x() {
    let native = NativeWindow::open();
    let window = &native.window;
    window.set_title(Some("Hex Editor")).unwrap();
    window
        .set_default_size(DEFAULT_WIDTH, DEFAULT_HEIGHT)
        .unwrap();
    window.set_accept_focus(false);
    window.set_deletable(false);
    window.set_resizable(false);
    window.widget().show().unwrap();
    assert!(
        native.settle_until(|| window.widget().get_mapped()),
        "toplevel maps"
    );
    let id = native.native_id();
    let mut observer = connect();
    let utf8 = atom(&mut observer, "UTF8_STRING").id();
    let name = read_property(&mut observer, id, "_NET_WM_NAME").expect("_NET_WM_NAME");
    assert_eq!((name.type_id, name.format), (utf8, 8));
    assert_eq!(name.bytes, b"Hex Editor");
    let hints = read_property(&mut observer, id, "WM_HINTS").expect("WM_HINTS");
    let hints = words(&hints.bytes);
    assert_ne!(hints[0] & INPUT_HINT_FLAG, 0);
    assert_eq!(hints[1], 0, "accept-focus false clears the input hint");
    let motif = read_property(&mut observer, id, "_MOTIF_WM_HINTS").expect("Motif hints");
    let motif = words(&motif.bytes);
    assert_ne!(motif[0] & MOTIF_FUNCTIONS_FLAG, 0);
    assert_eq!(
        motif[1], MOTIF_ALL_EXCEPT_CLOSE,
        "deletable false removes close"
    );
    let normal = read_property(&mut observer, id, "WM_NORMAL_HINTS").expect("size hints");
    let normal = words(&normal.bytes);
    assert_eq!(
        normal[0] & (MIN_SIZE_FLAG | MAX_SIZE_FLAG),
        MIN_SIZE_FLAG | MAX_SIZE_FLAG
    );
    assert_eq!((normal[5], normal[6]), (normal[7], normal[8]), "fixed size");
    assert_eq!(
        (normal[5], normal[6]),
        (DEFAULT_WIDTH as u32, DEFAULT_HEIGHT as u32)
    );
    let peer = observer.peer_window(id).unwrap();
    let geometry = observer.query_window_geometry(peer).unwrap().geometry;
    assert_eq!(
        (i32::from(geometry.width), i32::from(geometry.height)),
        (DEFAULT_WIDTH, DEFAULT_HEIGHT),
        "the default size is the initial native size"
    );
    window.set_title(Some("Renamed")).unwrap();
    assert!(
        native.settle_until(|| {
            read_property(&mut observer, id, "_NET_WM_NAME").map(|p| p.bytes)
                == Some(b"Renamed".to_vec())
        }),
        "title changes reach the realized window"
    );
    window.set_title(None).unwrap();
    assert!(native.settle_until(|| {
        read_property(&mut observer, id, "_NET_WM_NAME").map(|p| p.bytes) == Some(Vec::new())
    }));
}

#[test]
fn titles_store_nullable_bounded_text_and_notify_committed_histories() {
    let window = Window::new();
    assert_eq!(window.title(), None);
    let history = Rc::new(RefCell::new(Vec::new()));
    let sink = history.clone();
    window.connect_changed(move |change| {
        if change.kind == WindowChangeKind::Title {
            sink.borrow_mut()
                .push((change.before.title.clone(), change.after.title.clone()));
        }
    });
    window.set_title(Some("")).unwrap();
    window.set_title(Some("")).unwrap();
    window.set_title(None).unwrap();
    assert_eq!(
        history.borrow_mut().drain(..).collect::<Vec<_>>(),
        [(None, Some("".into())), (Some("".into()), None)],
        "None and empty differ; equal writes are silent"
    );
    assert_eq!(
        window.set_title(Some("a\0b")),
        Err(WindowError::InvalidTitle)
    );
    let long = "é".repeat(TITLE_LIMIT);
    window.set_title(Some(&long)).unwrap();
    assert_eq!(
        window.set_title(Some("bad\0")),
        Err(WindowError::InvalidTitle)
    );
    assert_eq!(
        window.title().as_deref(),
        Some(long.as_str()),
        "refusals keep the title"
    );
    history.borrow_mut().clear();
    let reentrant = window.clone();
    let once = Rc::new(RefCell::new(false));
    window.connect_changed(move |change| {
        if change.kind == WindowChangeKind::Title && !once.replace(true) {
            reentrant.set_title(Some("inner")).unwrap();
        }
    });
    window.set_title(Some("outer")).unwrap();
    let entries = history.borrow().clone();
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[0].1.as_deref(),
        Some("outer"),
        "the original commit stays historical"
    );
    assert_eq!(entries[1].1.as_deref(), Some("inner"));
    assert_eq!(window.title().as_deref(), Some("inner"));
    window.widget().destroy();
    assert!(window.set_title(Some("late")).is_err());
}

#[test]
fn content_and_titlebar_slots_own_exclusive_children_and_release_them() {
    let window = Window::new();
    let changes = kinds(&window);
    let (first, first_owned) = label("first");
    let (_, second_owned) = label("second");
    let (_, bar_owned) = header(Some("Bar"));
    assert!(window.set_child(Some(&first_owned)).unwrap().is_none());
    assert!(
        window.set_child(Some(&first_owned)).unwrap().is_none(),
        "same body is a no-op"
    );
    let replaced = window
        .set_child(Some(&second_owned))
        .unwrap()
        .expect("old child returns");
    assert!(replaced.shares_object_with(&first_owned));
    assert!(
        first.widget().container_parent().is_none(),
        "the old body is released"
    );
    window.set_titlebar(Some(&bar_owned)).unwrap();
    let other = Window::new();
    assert!(
        other.set_child(Some(&second_owned)).is_err(),
        "claims are exclusive"
    );
    let owner = OwnedWidget::new(window.clone());
    let all = owner.all_children().unwrap();
    assert_eq!(all.len(), 2);
    assert!(all[0].shares_object_with(&second_owned), "content first");
    assert!(
        all[1].shares_object_with(&bar_owned),
        "then the admitted titlebar"
    );
    let public = owner.children().unwrap();
    assert_eq!(
        public.len(),
        2,
        "gtk_window_forall visits the custom titlebar without internals (hex2-h06 probe)"
    );
    assert!(
        public[1].shares_object_with(&bar_owned),
        "after the content"
    );
    let recorded: Vec<_> = changes.borrow_mut().drain(..).collect();
    assert!(recorded.contains(&WindowChangeKind::Slot(WindowSlot::Content)));
    assert!(recorded.contains(&WindowChangeKind::Slot(WindowSlot::Titlebar)));
    second_owned.widget_state().destroy();
    assert!(
        window.child().is_none(),
        "a destroyed child leaves only its slot"
    );
    assert!(window.titlebar().is_some());
    let (kept, kept_owned) = label("kept");
    window.set_child(Some(&kept_owned)).unwrap();
    window.widget().destroy();
    assert!(
        kept.widget().is_destroyed(),
        "window destruction destroys admitted children"
    );
    assert!(bar_owned.widget_state().is_destroyed());
    assert!(matches!(
        window.set_child(Some(&first_owned)),
        Err(WindowError::Widget(WidgetError::Destroyed))
    ));
}

#[test]
fn chrome_geometry_splits_client_bounds_and_picks_half_open_slots() {
    let window = Window::new();
    let (_, content) = label("content");
    let (bar, bar_owned) = header(Some("t"));
    window.set_child(Some(&content)).unwrap();
    window.set_titlebar(Some(&bar_owned)).unwrap();
    window.widget().set_visible(true).unwrap();
    let bounds = hex_toolkit::geometry::PixelRect::new(10, 20, 100, 80).unwrap();
    let geometry = window.chrome_geometry(bounds, 30).unwrap();
    assert_eq!(
        geometry.titlebar.unwrap(),
        hex_toolkit::geometry::PixelRect::new(10, 20, 100, 30).unwrap()
    );
    assert_eq!(
        geometry.content.unwrap(),
        hex_toolkit::geometry::PixelRect::new(10, 50, 100, 50).unwrap()
    );
    assert_eq!(
        window.pick_chrome(&geometry, 10, 20),
        Some(WindowSlot::Titlebar)
    );
    assert_eq!(
        window.pick_chrome(&geometry, 109, 49),
        Some(WindowSlot::Titlebar)
    );
    assert_eq!(
        window.pick_chrome(&geometry, 10, 50),
        Some(WindowSlot::Content),
        "half-open edge"
    );
    assert_eq!(window.pick_chrome(&geometry, 110, 60), None);
    assert_eq!(window.pick_chrome(&geometry, 50, 100), None);
    bar.widget().set_sensitive(false).unwrap();
    assert_eq!(
        window.pick_chrome(&geometry, 50, 30),
        None,
        "insensitive titlebars refuse"
    );
    for (height, label) in [
        (0, "a visible titlebar needs height"),
        (80, "content needs room"),
        (81, "too tall"),
    ] {
        assert_eq!(
            window.chrome_geometry(bounds, height),
            Err(WindowError::InvalidTitlebarHeight),
            "{label}"
        );
    }
    let empty = hex_toolkit::geometry::PixelRect::new(0, 0, 0, 10).unwrap();
    assert_eq!(
        window.chrome_geometry(empty, 1),
        Err(WindowError::InvalidBounds)
    );
    bar.widget().set_visible(false).unwrap();
    let flat = window.chrome_geometry(bounds, 0).unwrap();
    assert_eq!(flat.titlebar, None);
    assert_eq!(
        flat.content,
        Some(bounds),
        "a hidden titlebar leaves the whole client"
    );
}

#[test]
fn header_bar_titles_synchronize_with_their_window_without_echo() {
    let window = Window::new();
    window.set_title(Some("Window")).unwrap();
    let (bar, bar_owned) = header(Some("Header"));
    let titles = Rc::new(RefCell::new(Vec::new()));
    let sink = titles.clone();
    window.connect_changed(move |change| {
        if change.kind == WindowChangeKind::Title {
            sink.borrow_mut()
                .push(change.after.title.as_deref().map(str::to_owned));
        }
    });
    window.set_titlebar(Some(&bar_owned)).unwrap();
    assert_eq!(
        window.title().as_deref(),
        Some("Header"),
        "admission adopts the bar title"
    );
    assert_eq!(
        bar.title().as_deref(),
        Some("Header"),
        "the bar is not overwritten"
    );
    window.set_title(Some("Forward")).unwrap();
    assert_eq!(bar.title().as_deref(), Some("Forward"));
    bar.set_title(Some("Reverse")).unwrap();
    assert_eq!(window.title().as_deref(), Some("Reverse"));
    window.set_title(None).unwrap();
    assert_eq!(
        bar.title().as_deref(),
        Some(""),
        "None forwards as empty text"
    );
    assert_eq!(
        window.title().as_deref(),
        Some(""),
        "the bar's empty title feeds back, as GTK's notify::title handler does"
    );
    assert_eq!(
        titles.borrow().clone(),
        [
            Some("Header".to_owned()),
            Some("Forward".to_owned()),
            Some("Reverse".to_owned()),
            Some(String::new()),
            None,
        ],
        "the nested feedback commit is delivered first, as GTK notifies; the outer None stays historical"
    );
    let (replacement, replacement_owned) = header(Some("Second"));
    window.set_titlebar(Some(&replacement_owned)).unwrap();
    assert_eq!(window.title().as_deref(), Some("Second"));
    bar.set_title(Some("Retired")).unwrap();
    assert_eq!(
        window.title().as_deref(),
        Some("Second"),
        "retired bars stop forwarding"
    );
    replacement.widget().set_visible(false).unwrap();
    replacement.set_title(Some("Hidden")).unwrap();
    assert_eq!(
        window.title().as_deref(),
        Some("Hidden"),
        "child visibility does not retire it"
    );
    window.set_titlebar(None).unwrap();
    replacement.set_title(Some("Detached")).unwrap();
    assert_eq!(window.title().as_deref(), Some("Hidden"));
}

#[test]
fn default_size_and_toplevel_policies_commit_changed_only_histories() {
    let window = Window::new();
    let unset = window.default_size();
    assert_eq!((unset.width, unset.height), (-1, -1));
    assert!(window.resizable() && window.deletable() && window.accept_focus());
    let changes = kinds(&window);
    window.set_default_size(0, 300).unwrap();
    let size = window.default_size();
    assert_eq!(
        (size.width, size.height),
        (1, 300),
        "zero normalizes to one"
    );
    assert_eq!(
        window.set_default_size(-2, 5),
        Err(WindowError::InvalidDefaultSize)
    );
    assert_eq!(
        window.default_size().height,
        300,
        "a refused pair changes neither axis"
    );
    window.set_resizable(false);
    window.set_resizable(false);
    window.set_deletable(false);
    window.set_accept_focus(false);
    window.set_accept_focus(false);
    assert_eq!(
        changes.borrow_mut().drain(..).collect::<Vec<_>>(),
        [
            WindowChangeKind::DefaultSize,
            WindowChangeKind::Resizable,
            WindowChangeKind::Deletable,
            WindowChangeKind::AcceptFocus,
        ]
    );
    let (bar, bar_owned) = header(Some("t"));
    bar.set_show_close_button(true);
    window.set_titlebar(Some(&bar_owned)).unwrap();
    let context = hex_toolkit::header_bar::HeaderBarDecorationContext {
        is_toplevel: true,
        sovereign: true,
        resizable: true,
        deletable: true,
        maximized: false,
        window_icon_available: false,
        application_menu_available: false,
        shell_shows_application_menu: false,
    };
    let plan = window.capture_titlebar_decorations(context, None).unwrap();
    let kinds_planned: Vec<_> = plan.items().iter().map(|item| item.kind).collect();
    assert_eq!(
        kinds_planned,
        [hex_toolkit::header_bar::HeaderBarDecorationKind::Minimize],
        "window resizable and deletable policies filter maximize and close"
    );
    let bare = Window::new();
    assert!(
        bare.capture_titlebar_decorations(context, None).is_err(),
        "needs a HeaderBar"
    );
}

#[test]
fn default_and_focus_selection_require_permission_and_activate_once() {
    let window = Window::new();
    let column = hex_toolkit::widget_box::WidgetBox::new(
        hex_toolkit::box_layout::BoxOrientation::Vertical,
        0,
    );
    let column_owned = OwnedWidget::new(column.clone());
    window.set_child(Some(&column_owned)).unwrap();
    let ok = Button::new("OK");
    let other = Button::new("Other");
    let ok_owned = OwnedWidget::new(ok.clone());
    let other_owned = OwnedWidget::new(other.clone());
    column
        .pack_start(ok_owned.clone(), false, false, 0)
        .unwrap();
    column
        .pack_start(other_owned.clone(), false, false, 0)
        .unwrap();
    window.widget().show_all().unwrap();
    assert_eq!(
        window.set_default_widget(Some(&ok_owned)),
        Err(WindowError::CannotDefault)
    );
    ok.widget().set_can_default(true).unwrap();
    window.set_default_widget(Some(&ok_owned)).unwrap();
    assert!(
        matches!(window.get_default_widget(), Some(WindowDefaultTarget::Widget(ref w)) if w.shares_object_with(&ok_owned))
    );
    assert!(
        window.get_default_button().is_some(),
        "Button defaults keep the legacy view"
    );
    ok.widget().set_can_default(false).unwrap();
    assert!(
        window.get_default_widget().is_some(),
        "later permission changes keep the default"
    );
    let clicks = Log::default();
    for (button, name) in [(&ok, "ok"), (&other, "other")] {
        let sink = clicks.clone();
        button
            .connect_action(hex_toolkit::widget::ButtonAction::Activate, move |_| {
                sink.push(name)
            })
            .unwrap();
    }
    assert!(window.activate_default());
    assert_eq!(clicks.take(), ["ok"]);
    window.set_focus(Some(&other_owned)).unwrap();
    assert!(window.get_focus().unwrap().shares_object_with(&other_owned));
    assert!(window.activate_default());
    assert_eq!(
        clicks.take(),
        ["other"],
        "a focused receives-default button takes precedence"
    );
    assert!(window.activate_focus());
    assert_eq!(clicks.take(), ["other"]);
    let stranger = OwnedWidget::new(Button::new("x"));
    assert!(
        window.set_focus(Some(&stranger)).is_err(),
        "focus must be a descendant"
    );
    ok.widget().set_sensitive(false).unwrap();
    window.set_focus(None).unwrap();
    assert!(
        !window.activate_default(),
        "an insensitive default activates nothing"
    );
    assert!(clicks.take().is_empty());
    ok.widget().set_sensitive(true).unwrap();
    column_owned.widget_state().destroy();
    assert!(
        window.get_default_widget().is_none(),
        "destroyed defaults retire"
    );
    assert!(window.get_focus().is_none());
    assert!(!window.activate_default());
}
