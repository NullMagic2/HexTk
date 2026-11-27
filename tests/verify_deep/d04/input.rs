//! Module: hex_toolkit.tests.verify_deep.d04.input
//! Purpose: Verify GTK 3.24 Entry dispatch from real Xvfb input: Return activating the
//! Window's default widget through activates-default, and icon-press/icon-release from a
//! pointer click on an activatable icon.
//! Created: 2026-11-17
//! Architecture: Each scenario opens the d01 Scene (gtk_init on Xvfb, XTEST through xdotool)
//! holding a Box with an Entry and, where needed, a default Button; traces are pushed into one
//! NameLog and awaited with bounded settling.

use crate::deep_d01_harness::{PRIMARY_BUTTON, QUIET_PERIOD, Scene};
use crate::deep_d04_harness::{at, record_buffer};
use crate::fixture::{NATIVE_TIMEOUT, NameLog, NativeFixture, on_scenario_stack};
use hex_toolkit::TextBuffer;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::clipboard::ClipboardRuntime;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::entry::{Entry, EntryIconPosition};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::Button;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;
use std::sync::Arc;

const ICON_SIDE: u32 = 16;
const ENTRY_WIDTH: i32 = 200;
const CENTER_DIVISOR: i32 = 2;

fn icon_pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    let opaque = RgbaPixel {
        red: 0,
        green: 0,
        blue: u8::MAX,
        alpha: u8::MAX,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, opaque).unwrap(),
        RgbProfile::Srgb,
    ))
}

/// A Scene with a column holding the Entry and a can-default Button that is the default.
fn entry_and_default_button(entry: &Entry, button: &Button) -> Scene {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    entry.widget().set_size_request(ENTRY_WIDTH, -1).unwrap();
    column.add(OwnedWidget::new(entry.clone())).unwrap();
    column.add(OwnedWidget::new(button.clone())).unwrap();
    button.widget().set_can_default(true).unwrap();
    let scene = Scene::open(&OwnedWidget::new(column));
    assert!(button.widget().grab_default().unwrap() || button.widget().has_default());
    scene.focus_native();
    assert!(entry.widget().grab_focus().unwrap());
    assert!(scene.settle_until(|| entry.widget().has_focus()));
    scene
}

#[test]
fn return_in_an_activates_default_entry_clicks_the_default_button() {
    on_scenario_stack(|| {
        let entry = Entry::new("text").unwrap();
        let button = Button::new("OK");
        let scene = entry_and_default_button(&entry, &button);
        let log = NameLog::default();
        let sink = log.clone();
        entry.connect_activate(move |_| sink.push("entry:activate"));
        let sink = log.clone();
        entry.connect_activate_after(move |_| sink.push("entry:activate-after"));
        let sink = log.clone();
        button
            .connect_clicked(move |_| sink.push("button:clicked"))
            .unwrap();

        // activates-default is FALSE by default: Return only activates the entry.
        scene.key("Return");
        assert!(scene.settle_until(|| log.names().contains(&"entry:activate-after".to_owned())));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["entry:activate", "entry:activate-after"]);
        log.clear();

        entry.set_activates_default(true);
        scene.key("Return");
        assert!(scene.settle_until(|| log.names().contains(&"button:clicked".to_owned())));
        scene.settle_for(QUIET_PERIOD);
        // A realized button's activate only presses it; clicked follows from its activate
        // timeout (gtk_real_button_activate), after the entry's emission has finished.
        assert_eq!(
            log.names(),
            ["entry:activate", "entry:activate-after", "button:clicked"]
        );
        assert_eq!(entry.get_text().unwrap(), "text", "Return inserts nothing");
    });
}

#[test]
fn clicking_an_activatable_icon_emits_press_then_release() {
    on_scenario_stack(|| {
        let entry = Entry::new("icon").unwrap();
        entry.set_icon_from_pixbuf(EntryIconPosition::Secondary, Some(icon_pixels()));
        entry.set_icon_activatable(EntryIconPosition::Secondary, true);
        let button = Button::new("other");
        let scene = entry_and_default_button(&entry, &button);
        let log = NameLog::default();
        let sink = log.clone();
        entry.connect_icon_button(move |event| {
            let side = match event.position {
                EntryIconPosition::Primary => "primary",
                EntryIconPosition::Secondary => "secondary",
            };
            let phase = if event.pressed { "press" } else { "release" };
            sink.push(&format!("icon-{phase}:{side}"));
        });
        let area = entry
            .allocated_icon_area(EntryIconPosition::Secondary)
            .unwrap();
        assert!(area.width > 0 && area.height > 0, "{area:?}");
        let point = scene.point_in(
            &entry.widget(),
            area.x + area.width / CENTER_DIVISOR,
            area.y + area.height / CENTER_DIVISOR,
        );
        scene.click_at(point, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() == 2), "{:?}", log.names());
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            log.names(),
            ["icon-press:secondary", "icon-release:secondary"]
        );
        assert_eq!(entry.get_text().unwrap(), "icon");

        // An insensitive icon swallows the click without signals.
        log.clear();
        entry.set_icon_sensitive(EntryIconPosition::Secondary, false);
        scene.click_at(point, PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert!(log.names().is_empty(), "{:?}", log.names());
    });
}

#[test]
fn a_copied_range_pastes_into_another_buffer_inside_one_user_action() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let runtime = ClipboardRuntime::native(
            fixture.context.clone(),
            Rc::new(|| hex_toolkit::gdk_desktop::GDK_CURRENT_TIME),
        );
        let clipboard = runtime.get_default(&fixture.display().identity()).unwrap();
        let source = TextBuffer::from_text("copy this part").unwrap();
        source.select_range(at(&source, 5), at(&source, 9)).unwrap();
        fixture
            .context
            .wait_future(source.copy_clipboard(&clipboard), NATIVE_TIMEOUT)
            .expect("copy finishes")
            .expect("copy claims CLIPBOARD");
        assert_eq!(
            source.text(),
            "copy this part",
            "copying leaves the source alone"
        );

        let target = TextBuffer::from_text("[]").unwrap();
        target.place_cursor(at(&target, 1)).unwrap();
        let log = NameLog::default();
        record_buffer(&target, &log);
        let sink = log.clone();
        target.connect_paste_done(move |_| sink.push("paste-done"));
        fixture
            .context
            .wait_future(
                target.paste_clipboard(&clipboard, None, true),
                NATIVE_TIMEOUT,
            )
            .expect("paste finishes")
            .expect("paste succeeds");
        assert_eq!(target.text(), "[this]");
        let names = log.names();
        let begin = names
            .iter()
            .position(|name| name == "begin-user-action")
            .unwrap();
        let end = names
            .iter()
            .position(|name| name == "end-user-action")
            .unwrap();
        let inserted = names
            .iter()
            .position(|name| name.starts_with("insert-text:"))
            .unwrap();
        let done = names.iter().position(|name| name == "paste-done").unwrap();
        assert!(
            begin < inserted && inserted < end && end < done,
            "{names:?}"
        );
        assert_eq!(
            target.cursor_position(),
            5,
            "the cursor follows the pasted text"
        );
    });
}
