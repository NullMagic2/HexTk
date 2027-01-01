//! ColorButton input through HexTk's ordinary widget event route.
use hex_toolkit::{
    ColorButton, ColorButtonVariant, ColorChooserDialog, Entry, GdkRgba, OwnedWidget, ResponseId,
    SwatchShape, WidgetState, Window,
    gdk_event::{
        GdkEvent, GdkEventPayload as P, GdkEventPoint, GdkEventType as E, GdkPointerEvent,
    },
    scaling::ScaleFactor,
};
use std::{cell::Cell, rc::Rc};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

fn setup() -> Result<(ColorButton, Window)> {
    setup_button(ColorButton::new()?)
}

fn setup_button(dial: ColorButton) -> Result<(ColorButton, Window)> {
    let win = Window::new();
    win.install_base_header_bar(Some("Color"), true)?;
    win.set_child(Some(&OwnedWidget::new(dial.clone())))?;
    win.widget().show_all()?;
    win.render_offscreen_surface(150, 150, ScaleFactor::default())?;
    Ok((dial, win))
}

fn send(dial: &ColorButton, kind: E, payload: P) {
    let mut ev = GdkEvent::new(kind);
    ev.set_payload(payload).unwrap();
    assert!(dial.widget().emit_event(&ev, true), "unhandled {kind:?}");
}

fn pointer(dial: &ColorButton, kind: E, x: f64, y: f64) {
    let a = dial.widget().allocation();
    let pointer = GdkPointerEvent {
        position: GdkEventPoint {
            x: x + f64::from(a.width / 2),
            y: y + f64::from(a.height / 2),
        },
        ..Default::default()
    };
    send(
        dial,
        kind,
        if kind == E::MotionNotify {
            P::Motion {
                pointer,
                is_hint: false,
            }
        } else {
            P::Button { pointer, button: 1 }
        },
    );
}

fn key(dial: &ColorButton, name: &str, state: u32) {
    send(
        dial,
        E::KeyPress,
        P::Key {
            keyval: hex_toolkit::keysym::keyval_from_name(name),
            hardware_keycode: 0,
            group: 0,
            state,
            time: 100,
            text: vec![],
            is_modifier: false,
        },
    );
}

#[test]
fn yellow_is_visible_on_the_rim_without_tinting_the_sample() -> Result {
    let (dial, win) = setup()?;
    dial.set_rgba(GdkRgba::parse("#3465a4")?)?;
    for scale in [1, 2] {
        let surface = win.render_offscreen_surface(150, 150, ScaleFactor::new(scale, 1)?)?;
        let a = dial.widget().allocation();
        let x = (a.x + a.width / 2) as u32 * scale;
        let y = (a.y + a.height / 2) as u32 * scale;
        let sample = surface.pixel(x, y).unwrap();
        assert_eq!([sample.red, sample.green, sample.blue], [0x34, 0x65, 0xa4]);
        // Yellow is 60 degrees clockwise from the top, at radius 22.
        let yellow = surface.pixel(x + 19 * scale, y - 11 * scale).unwrap();
        assert!(
            yellow.red > 230 && yellow.green > 230 && yellow.blue < 90,
            "{yellow:?}"
        );
    }
    win.widget().destroy();
    Ok(())
}

#[test]
fn double_click_and_keyboard_use_the_native_chooser() -> Result {
    let (dial, win) = setup()?;
    let start = GdkRgba::parse("#3465a4")?;
    let next = GdkRgba::parse("#729fcf")?;
    dial.set_rgba(start)?;
    let hits = Rc::new(Cell::new(0));
    let log = hits.clone();
    dial.connect_color_set(move |_| log.set(log.get() + 1));
    pointer(&dial, E::ButtonPress, 0., 0.);
    pointer(&dial, E::ButtonRelease, 0., 0.);
    assert!(dial.editor_window().is_none());
    pointer(&dial, E::ButtonPress, 0., 0.);
    pointer(&dial, E::DoubleButtonPress, 0., 0.);
    pointer(&dial, E::ButtonRelease, 0., 0.);
    let ed = dial.editor_window().unwrap();
    assert!(ed.window().widget().is_visible());
    assert_eq!(ed.get_rgba(), start);
    ed.set_rgba(next)?;
    ed.dialog().response(ResponseId::CANCEL)?;
    assert!(!ed.window().widget().is_visible());
    assert_eq!(dial.get_rgba(), start);
    assert_eq!(hits.get(), 0);
    key(&dial, "Return", 0);
    assert!(ed.window().widget().is_visible());
    assert_eq!(ed.get_rgba(), start);
    ed.set_rgba(next)?;
    ed.dialog().response(ResponseId::OK)?;
    assert_eq!(dial.get_rgba(), next);
    assert_eq!(hits.get(), 1);
    key(&dial, "space", 0);
    assert!(ed.window().widget().is_visible());
    ed.dialog().response(ResponseId::CANCEL)?;
    win.widget().destroy();
    Ok(())
}

#[test]
fn drag_commits_once_escape_restores_and_arrows_preserve_alpha() -> Result {
    let (dial, win) = setup()?;
    let start = GdkRgba::new(1., 0., 0., 0.5);
    dial.set_rgba(start)?;
    let hits = Rc::new(Cell::new(0));
    let log = hits.clone();
    dial.connect_color_set(move |_| log.set(log.get() + 1));
    pointer(&dial, E::ButtonPress, 0., -21.);
    pointer(&dial, E::MotionNotify, 21., 0.);
    pointer(&dial, E::MotionNotify, 0., 21.);
    assert_eq!(hits.get(), 0);
    pointer(&dial, E::ButtonRelease, 0., 21.);
    let cyan = GdkRgba::new(0., 1., 1., 0.5);
    assert_eq!(dial.get_rgba(), cyan);
    assert_eq!(hits.get(), 1);
    pointer(&dial, E::ButtonPress, 0., 0.);
    pointer(&dial, E::MotionNotify, -18., 12.);
    assert_ne!(dial.get_rgba(), cyan);
    key(&dial, "Escape", 0);
    assert_eq!(dial.get_rgba(), cyan);
    assert_eq!(hits.get(), 1);
    key(&dial, "Down", 0);
    assert!(dial.get_rgba().blue < 1.);
    key(&dial, "Left", hex_toolkit::accelerator::ACCEL_SHIFT);
    assert!(dial.get_rgba().red > 0.);
    key(&dial, "Right", 0);
    assert!(dial.get_rgba().green < dial.get_rgba().blue);
    assert_eq!(dial.get_rgba().alpha, 0.5);
    assert_eq!(hits.get(), 4);
    win.widget().destroy();
    Ok(())
}

#[test]
fn square_drag_locks_to_the_pressed_part_and_preserves_alpha() -> Result {
    let (button, win) = setup_button(ColorButton::with_variant(ColorButtonVariant::Square)?)?;
    let hits = Rc::new(Cell::new(0));
    let count = hits.clone();
    button.connect_color_set(move |_| count.set(count.get() + 1));
    button.set_rgba(GdkRgba::new(1., 0., 0., 0.4))?;
    pointer(&button, E::ButtonPress, 29., -20.);
    pointer(&button, E::MotionNotify, -9., 0.);
    pointer(&button, E::ButtonRelease, -9., 0.);
    let cyan = GdkRgba::new(0., 1., 1., 0.4);
    assert_eq!(button.get_rgba(), cyan);
    assert_eq!(hits.get(), 1);
    pointer(&button, E::ButtonPress, -15., -10.);
    pointer(&button, E::MotionNotify, -9., 0.);
    assert_eq!(button.get_rgba(), GdkRgba::new(0.25, 0.5, 0.5, 0.4));
    pointer(&button, E::MotionNotify, 29., 50.);
    assert_eq!(button.get_rgba(), GdkRgba::new(0., 0., 0., 0.4));
    key(&button, "Escape", 0);
    assert_eq!(button.get_rgba(), cyan);
    assert_eq!(hits.get(), 1);
    pointer(&button, E::ButtonPress, -9., 0.);
    pointer(&button, E::MotionNotify, 29., 0.);
    pointer(&button, E::ButtonRelease, 29., 0.);
    assert_eq!(button.get_rgba(), GdkRgba::new(0., 0.5, 0.5, 0.4));
    assert_eq!(hits.get(), 2);
    win.widget().destroy();
    Ok(())
}

fn visible_entry(obj: OwnedWidget) -> Option<Entry> {
    if !obj.widget_state().is_visible() {
        return None;
    }
    if let Some(e) = obj.downcast_ref::<Entry>() {
        return Some(e.clone());
    }
    obj.all_children()
        .unwrap()
        .into_iter()
        .find_map(visible_entry)
}

#[test]
fn double_click_on_field_and_strip_opens_the_hex_editor() -> Result {
    let (button, win) = setup_button(ColorButton::with_variant(ColorButtonVariant::Square)?)?;
    let color = GdkRgba::parse("#3465a4")?;
    button.set_rgba(color)?;
    let hits = Rc::new(Cell::new(0));
    let count = hits.clone();
    button.connect_color_set(move |_| count.set(count.get() + 1));
    for (x, response) in [(-9., ResponseId::CANCEL), (29., ResponseId::OK)] {
        for kind in [
            E::ButtonPress,
            E::ButtonRelease,
            E::ButtonPress,
            E::DoubleButtonPress,
            E::ButtonRelease,
        ] {
            pointer(&button, kind, x, 8.);
        }
        let dialog = button.editor_window().unwrap();
        assert!(dialog.window().widget().is_visible());
        dialog.window().widget().set_mapped(true)?;
        dialog.window().widget().show_all()?;
        let pages = OwnedWidget::new(dialog.chooser()).all_children()?;
        assert_eq!(
            pages
                .iter()
                .filter(|p| p.widget_state().is_visible())
                .count(),
            1
        );
        let field = visible_entry(OwnedWidget::new(dialog.chooser())).expect("precise editor");
        assert_eq!(field.get_text()?.to_ascii_lowercase(), "#3465a4");
        field.set_text("#ff8000")?;
        if response == ResponseId::CANCEL {
            field.activate()?;
        }
        assert_eq!(button.get_rgba(), color);
        assert_eq!(hits.get(), 0);
        dialog.dialog().response(response)?;
        assert!(!dialog.window().widget().is_visible());
        dialog.window().widget().set_mapped(false)?;
    }
    let selected = button.get_rgba();
    assert_eq!(selected.red, 1.);
    assert!((selected.green - 128. / 255.).abs() < 1e-9);
    assert_eq!(selected.blue, 0.);
    assert_eq!(hits.get(), 1);
    win.widget().destroy();
    Ok(())
}

fn swatches(chooser: &ColorChooserDialog) -> Result<Vec<WidgetState>> {
    fn collect(o: OwnedWidget, out: &mut Vec<WidgetState>) -> Result {
        let w = o.widget_state();
        if !w.is_visible() {
            return Ok(());
        }
        if w.get_name().as_ref() == "GtkColorSwatch"
            || w.name().as_deref() == Some("add-color-button")
        {
            out.push(w);
        }
        for child in o.all_children()? {
            collect(child, out)?;
        }
        Ok(())
    }
    let mut out = vec![];
    collect(OwnedWidget::new(chooser.chooser()), &mut out)?;
    Ok(out)
}

fn click_swatch(widget: &WidgetState) {
    let mut ev = GdkEvent::new(E::ButtonPress);
    ev.set_payload(P::Button {
        pointer: GdkPointerEvent::default(),
        button: 1,
    })
    .unwrap();
    assert!(widget.emit_event(&ev, true));
}

#[test]
fn chooser_shapes_preserve_layout_and_selection() -> Result {
    let d = ColorChooserDialog::new(Some("Choose a color"), None)?;
    assert_eq!(d.shape(), SwatchShape::Round);
    let win = d.window();
    win.widget().show_all()?;
    let (_, sz) = win.widget().get_preferred_size()?;
    let render = |scale| win.render_offscreen_surface(sz.width as u32, sz.height as u32, scale);
    render(ScaleFactor::default())?;
    let items = swatches(&d)?;
    assert_eq!(items.len(), 33);
    let add = items.last().unwrap();
    assert_eq!(add.name().as_deref(), Some("add-color-button"));
    assert_eq!(add.allocation().x, items[7].allocation().x);
    for pair in items[..8].windows(2) {
        let a = pair[0].allocation();
        assert_eq!(pair[1].allocation().x - a.x - a.width, 8);
    }
    let blue = &items[13];
    click_swatch(blue);
    assert_eq!(d.get_rgba(), GdkRgba::parse("#0879ed")?);
    assert!(visible_entry(OwnedWidget::new(d.chooser())).is_none());
    let layout = items
        .iter()
        .map(WidgetState::allocation)
        .collect::<Vec<_>>();
    for scale in [
        ScaleFactor::default(),
        ScaleFactor::new(3, 2)?,
        ScaleFactor::new(2, 1)?,
    ] {
        d.set_shape(SwatchShape::Round)?;
        let round = render(scale)?;
        d.set_shape(SwatchShape::Square)?;
        let square = render(scale)?;
        for idx in [0, 13, 32] {
            let a = layout[idx];
            let x = scale.snap_edge(i64::from(a.x + 8))? as u32;
            let y = scale.snap_edge(i64::from(a.y + 8))? as u32;
            assert_ne!(
                round.pixel(x, y),
                square.pixel(x, y),
                "shape didn't change for {idx}"
            );
        }
        assert_eq!(
            layout,
            items
                .iter()
                .map(WidgetState::allocation)
                .collect::<Vec<_>>()
        );
        assert_eq!(d.get_rgba(), GdkRgba::parse("#0879ed")?);
    }
    for hex in [
        "#111111", "#222222", "#333333", "#444444", "#555555", "#666666", "#777777", "#888888",
    ] {
        d.set_rgba(GdkRgba::parse(hex)?)?;
    }
    render(ScaleFactor::default())?;
    let full = swatches(&d)?;
    assert_eq!(full.len(), 40);
    for i in 0..8 {
        assert_eq!(full[32 + i].allocation().x, layout[i].x);
        assert_eq!(full[32 + i].allocation().y, layout[32].y);
    }
    win.widget().destroy();
    Ok(())
}

#[test]
fn plus_opens_precise_editor_and_only_select_commits() -> Result {
    let (button, win) = setup()?;
    let start = GdkRgba::parse("#0879ed")?;
    button.set_rgba(start)?;
    for response in [ResponseId::CANCEL, ResponseId::OK] {
        let dialog = button.open_editor()?;
        let add = swatches(&dialog)?.pop().unwrap();
        // The palette owns a native button, which activates on release.
        let win = dialog.window();
        win.widget().show_all()?;
        let size = win.widget().get_preferred_size()?.1;
        win.render_offscreen_surface(
            size.width as u32,
            size.height as u32,
            ScaleFactor::default(),
        )?;
        for kind in [E::ButtonPress, E::ButtonRelease] {
            let mut ev = GdkEvent::new(kind);
            ev.set_payload(P::Button {
                pointer: GdkPointerEvent {
                    position: GdkEventPoint { x: 24., y: 24. },
                    ..Default::default()
                },
                button: 1,
            })?;
            add.emit_event(&ev, true);
        }
        let entry = visible_entry(OwnedWidget::new(dialog.chooser())).unwrap();
        assert_eq!(entry.get_text()?.to_ascii_lowercase(), "#0879ed");
        entry.set_text("#00FF00")?;
        assert_eq!(button.get_rgba(), start);
        dialog.dialog().response(response)?;
        if response == ResponseId::CANCEL {
            assert_eq!(button.get_rgba(), start);
        }
    }
    assert_eq!(button.get_rgba(), GdkRgba::parse("#00ff00")?);
    let dialog = button.open_editor()?;
    assert_eq!(swatches(&dialog)?.len(), 34);
    dialog.dialog().response(ResponseId::CANCEL)?;
    win.widget().destroy();
    Ok(())
}

#[test]
fn standalone_swatch_is_independent_and_keyboard_accessible() -> Result {
    use hex_toolkit::{ColorSwatch, widget::WidgetStateFlags};
    let blue = GdkRgba::parse("#0879f7")?;
    let sw = ColorSwatch::new(blue)?;
    let win = Window::new();
    win.install_base_header_bar(Some("Swatch"), true)?;
    win.set_child(Some(&OwnedWidget::new(sw.clone())))?;
    win.widget().show_all()?;
    let draw = || win.render_offscreen_surface(256, 140, ScaleFactor::default());
    let normal = draw()?;
    assert_eq!(sw.shape(), SwatchShape::Round);
    assert_eq!(sw.get_rgba(), blue);
    assert!(!sw.is_selected());
    let selects = Rc::new(Cell::new(0));
    let hits = selects.clone();
    sw.connect_selected(move |_| hits.set(hits.get() + 1));
    let activations = Rc::new(Cell::new(0));
    let hits = activations.clone();
    sw.connect_activated(move |_| hits.set(hits.get() + 1));
    let key = |name: &str| {
        let mut event = GdkEvent::new(E::KeyPress);
        event
            .set_payload(P::Key {
                keyval: hex_toolkit::keysym::keyval_from_name(name),
                hardware_keycode: 0,
                group: 0,
                state: 0,
                time: 100,
                text: vec![],
                is_modifier: false,
            })
            .unwrap();
        sw.widget().emit_event(&event, true)
    };
    sw.widget().emit_event(&GdkEvent::new(E::EnterNotify), true);
    assert!(
        sw.widget()
            .get_state_flags()
            .contains(WidgetStateFlags::PRELIGHT)
    );
    assert!(normal.pixels() != draw()?.pixels());
    sw.widget().emit_event(&GdkEvent::new(E::LeaveNotify), true);
    assert!(
        !sw.widget()
            .get_state_flags()
            .contains(WidgetStateFlags::PRELIGHT)
    );
    assert!(key("space"));
    assert!(sw.is_selected());
    assert!(normal.pixels() != draw()?.pixels());
    click_swatch(&sw.widget());
    assert_eq!(selects.get(), 1);
    assert!(key("Return"));
    assert_eq!(activations.get(), 1);
    sw.set_selected(false)?;
    sw.widget().set_sensitive(false)?;
    key("space");
    assert!(!sw.is_selected());
    assert!(normal.pixels() != draw()?.pixels());
    sw.widget().set_sensitive(true)?;
    let changes = Rc::new(Cell::new(0));
    let hits = changes.clone();
    let id = sw.connect_color_changed(move |_| hits.set(hits.get() + 1));
    let transparent = GdkRgba::new(0.2, 0.8, 0.5, 0.4);
    sw.set_rgba(transparent)?;
    sw.set_rgba(transparent)?;
    assert_eq!(changes.get(), 1);
    let alpha = draw()?;
    sw.set_use_alpha(false)?;
    assert!(alpha.pixels() != draw()?.pixels());
    assert_eq!(sw.get_rgba(), transparent);
    assert!(sw.disconnect(id));
    sw.set_rgba(blue)?;
    assert_eq!(changes.get(), 1);
    sw.set_shape(SwatchShape::Square)?;
    assert!(normal.pixels() != draw()?.pixels());
    assert!(sw.set_rgba(GdkRgba::new(f64::NAN, 0., 0., 1.)).is_err());
    assert_eq!(sw.get_rgba(), blue);
    win.widget().destroy();
    Ok(())
}

#[test]
fn palette_owns_the_add_button_and_keeps_eight_pixel_gaps() -> Result {
    use hex_toolkit::{ColorPalette, ColorSwatch, widget::Button};
    let red = GdkRgba::parse("#ff343e")?;
    let blue = GdkRgba::parse("#0879f7")?;
    let p = ColorPalette::with_swatch_size(&[("Red", red), ("Blue", blue)], 52)?;
    let win = Window::new();
    let row = OwnedWidget::new(p.clone());
    win.set_child(Some(&row))?;
    win.widget().show_all()?;
    win.render_offscreen_surface(240, 80, ScaleFactor::default())?;
    let items = row.all_children()?;
    assert_eq!(items.len(), 3);
    let a = items[0].downcast_ref::<ColorSwatch>().unwrap();
    let b = items[1].downcast_ref::<ColorSwatch>().unwrap();
    assert!(items[2].downcast_ref::<Button>().is_some());
    for pair in items.windows(2) {
        let left = pair[0].widget_state().allocation();
        let right = pair[1].widget_state().allocation();
        assert_eq!(left.width, 52);
        assert_eq!(right.x - left.x - left.width, 8);
    }
    click_swatch(&b.widget());
    assert!(b.is_selected() && !a.is_selected());
    assert_eq!(p.get_rgba(), blue);
    let mut event = GdkEvent::new(E::KeyPress);
    event.set_payload(P::Key {
        keyval: hex_toolkit::keysym::keyval_from_name("Left"),
        hardware_keycode: 0,
        group: 0,
        state: 0,
        time: 0,
        text: vec![],
        is_modifier: false,
    })?;
    assert!(b.widget().emit_event(&event, true));
    assert!(a.is_selected() && !b.is_selected());
    assert_eq!(p.get_rgba(), red);
    win.widget().destroy();
    Ok(())
}
