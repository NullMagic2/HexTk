use hex_toolkit::{
    ButtonBoxStyle, Calendar, CalendarChange, CalendarDate, CalendarEntry, DialogWindow, GdkRgba,
    OwnedWidget, PlusPosition, ResponseId, SwatchShape, Window, scaling::ScaleFactor,
    text_attributes::TextAttributeWrap, widget::Button,
};
use std::{cell::RefCell, rc::Rc};

type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const DAY: CalendarDate = CalendarDate {
    year: 2026,
    month: 11,
    day: 23,
};

fn setup() -> Result<(Calendar, Window)> {
    let c = Calendar::with_date(DAY, 0)?;
    let win = Window::new();
    win.set_title(Some("Calendar"))?;
    win.install_base_header_bar(Some("Calendar"), true)?;
    win.set_child(Some(&OwnedWidget::new(c.clone())))?;
    win.widget().show_all()?;
    Ok((c, win))
}
fn click(dialog: &DialogWindow, id: ResponseId) -> Result {
    dialog
        .get_widget_for_response(id)
        .unwrap()
        .downcast_ref::<Button>()
        .unwrap()
        .clicked()?;
    Ok(())
}
#[test]
fn calendar_delete_uses_the_standard_modal_and_needs_explicit_confirmation() -> Result {
    let (c, win) = setup()?;
    let changes = Rc::new(RefCell::new(Vec::new()));
    let log = changes.clone();
    c.connect_entry_changed(move |change| log.borrow_mut().push(change.clone()));
    assert!(c.request_delete()?.is_none());
    assert!(!c.delete_button().widget().is_visible());
    c.details().get_buffer().set_text("Review")?;
    c.save_button().clicked()?;
    let saved = c.entry(DAY).unwrap();
    assert_eq!(saved.details, "Review");
    assert!(c.delete_button().widget().is_visible());
    c.details().get_buffer().set_text("Review the calendar")?;
    c.delete_button().clicked()?;
    assert!(c.take_class_error().is_none());
    let d = c.request_delete()?.unwrap();
    let w = d.window();
    assert!(w.get_modal());
    assert_eq!(
        w.transient_for().unwrap().snapshot().title,
        win.snapshot().title
    );
    assert_eq!(
        d.get_action_button_box().get_layout(),
        ButtonBoxStyle::Center
    );
    assert!(d.get_image().unwrap().widget_state().is_visible());
    assert_eq!(
        d.get_response_for_widget(w.get_default_button().unwrap().widget()),
        Some(ResponseId::CANCEL)
    );
    assert_eq!(
        d.get_response_for_widget(&w.get_focus().unwrap().widget_state()),
        Some(ResponseId::CANCEL)
    );
    w.render_offscreen_surface(460, 200, ScaleFactor::new(1, 1)?)?;
    let rect = |id| {
        d.get_widget_for_response(id)
            .unwrap()
            .widget_state()
            .allocation()
    };
    let (del, cancel) = (rect(ResponseId::OK), rect(ResponseId::CANCEL));
    assert!(del.x + del.width < cancel.x);
    assert!((del.x + cancel.x + cancel.width - 460).abs() <= 1);
    click(&d, ResponseId::CANCEL)?;
    assert!(w.widget().is_destroyed());
    assert_eq!(c.entry(DAY), Some(saved.clone()));
    assert_eq!(c.details().get_buffer().text(), "Review the calendar");
    c.request_delete()?
        .unwrap()
        .response(ResponseId::DELETE_EVENT)?;
    assert_eq!(c.entry(DAY), Some(saved.clone()));
    assert_eq!(changes.borrow().len(), 1);
    click(&c.request_delete()?.unwrap(), ResponseId::OK)?;
    assert!(c.entry(DAY).is_none());
    assert!(c.details().get_buffer().text().is_empty());
    assert!(!c.delete_button().widget().is_visible());
    assert_eq!(
        *changes.borrow(),
        [
            CalendarChange::Saved(DAY, saved),
            CalendarChange::Deleted(DAY)
        ]
    );
    win.widget().destroy();
    Ok(())
}
#[test]
fn drafts_colors_and_holidays_are_specific_to_a_date() -> Result {
    let (c, win) = setup()?;
    let next = CalendarDate { year: 2027, ..DAY };
    c.set_holiday(DAY, true)?;
    assert!(!c.is_holiday(next));
    let invalid = CalendarDate {
        year: 2026,
        month: 1,
        day: 29,
    };
    assert!(c.set_holiday(invalid, true).is_err());
    c.details().get_buffer().set_text("First")?;
    c.colors().select(1)?;
    let color = c.colors().get_rgba();
    c.reminder().set_active(Some(5))?;
    c.select_month(11, 2027)?;
    assert!(c.details().get_buffer().text().is_empty());
    c.details().get_buffer().set_text("Next year")?;
    c.save_entry()?;
    c.select_month(11, 2026)?;
    assert_eq!(c.details().get_buffer().text(), "First");
    assert_eq!(c.reminder().active(), Some(5));
    assert_eq!(c.colors().get_rgba(), color);
    c.save_entry()?;
    assert_eq!(c.entry(DAY).unwrap().reminder_minutes, Some(30));
    let dialog = c.request_delete()?.unwrap();
    c.select_month(11, 2027)?;
    click(&dialog, ResponseId::OK)?;
    assert!(c.entry(DAY).is_none());
    assert!(c.is_holiday(DAY));
    assert_eq!(c.entry(next).unwrap().details, "Next year");
    assert_eq!(c.details().get_buffer().text(), "Next year");
    let stale = c.request_delete()?.unwrap();
    let updated = CalendarEntry {
        details: "Updated".into(),
        color: GdkRgba::parse("#814658")?,
        reminder_minutes: None,
    };
    c.set_entry(next, updated.clone())?;
    click(&stale, ResponseId::OK)?;
    assert_eq!(c.entry(next), Some(updated));
    c.select_day(0)?;
    assert!(!c.save_button().widget().is_sensitive());
    assert!(c.save_entry().is_err());
    win.widget().destroy();
    Ok(())
}
#[test]
fn details_wrap_and_scroll_only_on_overflow() -> Result {
    let (c, win) = setup()?;
    let buf = c.details().get_buffer();
    assert_eq!(
        c.details().get_wrap_mode(),
        TextAttributeWrap::WordCharacter
    );
    for (width, height) in [(820, 520), (930, 602)] {
        for (text, overflow) in [
            ("A short note".to_string(), false),
            (
                "Αθήνα · São Paulo · Long description for a calendar event. ".repeat(40),
                true,
            ),
            ("Short again".into(), false),
        ] {
            buf.set_text(&text)?;
            win.render_offscreen_surface(width, height, ScaleFactor::new(1, 1)?)?;
            assert_eq!(
                c.details_scroll().vscrollbar().widget().is_child_visible(),
                overflow
            );
            assert!(!c.details_scroll().hscrollbar().widget().is_child_visible());
            assert!(
                c.save_button().widget().allocation().y
                    > c.details_scroll().widget().allocation().y
            );
            assert!(c.take_class_error().is_none());
            assert!(c.details_scroll().take_class_error().is_none());
        }
    }
    win.widget().destroy();
    Ok(())
}

#[test]
fn plus_position_moves_only_the_custom_button_in_both_directions() -> Result {
    use hex_toolkit::widget_layout::WidgetLayoutDirection::{LeftToRight, RightToLeft};
    let (c, win) = setup()?;
    let palette = c.colors();
    assert_eq!(palette.plus_position(), PlusPosition::Right);
    let children = OwnedWidget::new(palette.clone()).all_children()?;
    let (plus, presets) = children.split_last().unwrap();
    let plus = plus.widget_state();
    assert_eq!(plus.get_tooltip_text().as_deref(), Some("Choose color"));
    palette.select(2)?;
    let selected = palette.get_rgba();
    let scale = ScaleFactor::new(1, 1)?;
    for shape in [SwatchShape::Round, SwatchShape::Square] {
        palette.set_shape(shape)?;
        for direction in [LeftToRight, RightToLeft] {
            palette.widget().set_direction(Some(direction))?;
            for position in [PlusPosition::Right, PlusPosition::Left, PlusPosition::Right] {
                palette.set_plus_position(position)?;
                win.render_offscreen_surface(820, 520, scale)?;
                assert_eq!(palette.plus_position(), position);
                assert_eq!(palette.get_rgba(), selected);
                let x = plus.allocation().x;
                let xs: Vec<_> = presets
                    .iter()
                    .map(|p| p.widget_state().allocation().x)
                    .collect();
                assert!(
                    xs.iter().all(|&other| if position == PlusPosition::Left {
                        x < other
                    } else {
                        x > other
                    }),
                    "{shape:?} {direction:?} {position:?}: {x} vs {xs:?}"
                );
                assert!(
                    xs.windows(2)
                        .all(|pair| (pair[0] < pair[1]) == (direction == LeftToRight))
                );
            }
        }
    }
    win.widget().destroy();
    Ok(())
}

#[test]
fn custom_color_preserves_presets_and_can_be_cancelled() -> Result {
    let (c, win) = setup()?;
    let palette = c.colors();
    assert_eq!(palette.shape(), SwatchShape::Round);
    palette.set_shape(SwatchShape::Square)?;
    palette.set_plus_position(PlusPosition::Left)?;
    let blue = palette.get_rgba();
    let custom = GdkRgba::parse("#524162")?;
    let chooser = palette.open_editor()?;
    chooser.set_rgba(custom)?;
    click(&chooser.dialog(), ResponseId::CANCEL)?;
    assert_eq!(palette.get_rgba(), blue);
    let chooser = palette.open_editor()?;
    chooser.set_rgba(custom)?;
    click(&chooser.dialog(), ResponseId::OK)?;
    assert_eq!(palette.get_rgba(), custom);
    c.select_day(24)?;
    assert_eq!(palette.get_rgba(), blue);
    c.select_day(23)?;
    assert_eq!(palette.get_rgba(), custom);
    palette.set_plus_position(PlusPosition::Right)?;
    palette.set_shape(SwatchShape::Round)?;
    assert_eq!(palette.get_rgba(), custom);
    palette.select(4)?;
    assert_eq!(palette.get_rgba(), GdkRgba::parse("#7354da")?);
    win.widget().destroy();
    Ok(())
}

#[test]
fn collapsing_the_details_preserves_notes_and_fills_the_available_space_on_reopen() -> Result {
    let (c, win) = setup()?;
    let buffer = c.details().get_buffer();
    buffer.set_text("Retain this text")?;
    let exp = c.details_expander();
    exp.set_expanded(false)?;
    win.render_offscreen_surface(820, 520, ScaleFactor::new(1, 1)?)?;
    assert!(!c.details_scroll().widget().is_child_visible());
    exp.set_expanded(true)?;
    win.render_offscreen_surface(820, 520, ScaleFactor::new(1, 1)?)?;
    assert_eq!(buffer.text(), "Retain this text");
    let scroll = c.details_scroll().widget().allocation();
    let save = c.save_button().widget().allocation();
    assert_eq!(save.y - (scroll.y + scroll.height), 12);
    win.widget().destroy();
    Ok(())
}

// Drive a real calendar window and record the actual damage reaching each widget.
#[test]
fn calendar_redraws_stay_local_and_idle_frames_stop() -> Result {
    use hex_toolkit::{
        GdkFrameClock,
        gdk_event::{GdkEvent, GdkEventPayload, GdkEventType},
        geometry::{GdkRectangle, PixelDimensions},
        label_decoration::LabelAlignment,
        surface::{CpuSurface, RgbaPixel},
        widget::{Label, WidgetDrawContext},
    };
    fn map(obj: &OwnedWidget) -> Result {
        let w = obj.widget_state();
        if w.is_visible() && w.is_child_visible() {
            w.set_mapped(true)?;
            for child in obj.all_children()? {
                map(&child)?;
            }
        }
        Ok(())
    }
    let (c, win) = setup()?;
    let root = win.widget();
    let dims = PixelDimensions::new(820, 520)?;
    root.size_allocate(GdkRectangle {
        x: 0,
        y: 0,
        width: 820,
        height: 520,
    })?;
    map(&OwnedWidget::new(win.clone()))?;
    let label = c.details_expander().label_widget().unwrap();
    let heading = label.downcast_ref::<Label>().unwrap();
    let log = Rc::new(RefCell::new(Vec::new()));
    for (name, w) in [
        ("window", root.clone()),
        ("days", c.grid().widget()),
        ("notes", c.details().widget()),
        ("colors", c.colors().widget()),
        ("heading", heading.widget().clone()),
    ] {
        let seen = log.clone();
        w.connect_draw(move |e| {
            seen.borrow_mut().push((name, e.context.clip));
            false
        })?;
    }
    let clock = GdkFrameClock::new();
    let surface = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(
        &clock,
        Some(WidgetDrawContext::new(surface.clone(), dims.bounds())),
    )?;
    let settle = || -> Result {
        for _ in 0..20 {
            if !clock.drive_at(clock.get_frame_time()? + 20_000)? {
                return Ok(());
            }
            if let Some(e) = root.take_frame_error() {
                return Err(e.into());
            }
            if let Some(e) = root.take_frame_class_error() {
                return Err(e.into());
            }
        }
        panic!("calendar kept scheduling frames");
    };
    root.queue_draw()?;
    settle()?;
    assert!(log.take().contains(&("window", dims.bounds())));
    let check_update = |name: &str, expected: usize| -> Result {
        settle()?;
        let events = log.take();
        assert_eq!(
            events.iter().filter(|(k, _)| *k == name).count(),
            expected,
            "{events:?}"
        );
        for (widget, rect) in events {
            assert_ne!(rect, dims.bounds());
            if widget == "days" {
                assert!(rect.width() < 80 && rect.height() < 90);
            }
            if widget != "window" {
                assert_eq!(widget, name);
            }
        }
        Ok(())
    };
    // Switching from the logical start to the same physical edge changes
    // the alignment policy, but the pixels stay put.
    heading.set_alignment(LabelAlignment::Left);
    assert_eq!(heading.alignment(), LabelAlignment::Left);
    settle()?;
    assert!(log.take().is_empty());
    heading.set_alignment(LabelAlignment::Center);
    check_update("heading", 1)?;
    heading.set_alignment(LabelAlignment::Start);
    check_update("heading", 1)?;

    // Separated days must leave the intervening cell untouched.
    let cells = c.snapshot().cells;
    let day = cells.iter().position(|cell| cell.day == 25).unwrap();
    c.press_cell(day, false)?;
    check_update("days", 2)?;
    // Adjacent days share one clip, bounded by the width of two columns.
    let day = cells.iter().position(|cell| cell.day == 24).unwrap();
    c.press_cell(day, false)?;
    settle()?;
    let adjacent = log.take();
    let grid_width = c.grid().widget().allocation().width as u32;
    assert!(matches!(adjacent.as_slice(), [("window", a), ("days", b)]
        if a == b && a.width() <= 2 * grid_width.div_ceil(7) && a.height() < 90), "{adjacent:?}");
    let partial = surface.borrow().pixels().to_vec();
    c.grid().widget().queue_draw()?;
    settle()?;
    assert!(partial == surface.borrow().pixels(), "stale date selection");
    log.take();
    assert_eq!(c.focus_cell(), Some(day));
    win.set_focus_visible(true)?;
    let unfocused = surface.borrow().pixels().to_vec();
    for in_ in [true, false] {
        let mut event = GdkEvent::new(GdkEventType::FocusChange);
        event.set_payload(GdkEventPayload::Focus { in_ })?;
        c.grid().widget().send_focus_change(&event, true);
        check_update("days", 1)?;
        let partial = surface.borrow().pixels().to_vec();
        assert_eq!(partial != unfocused, in_);
        c.grid().widget().queue_draw()?;
        settle()?;
        assert!(partial == surface.borrow().pixels(), "stale focus pixels");
        log.take();
    }
    c.set_holiday(DAY, true)?;
    check_update("days", 1)?;
    // A clipped paint must be visually identical to rendering the entire grid.
    let partial = surface.borrow().pixels().to_vec();
    c.grid().widget().queue_draw()?;
    settle()?;
    assert!(
        partial == surface.borrow().pixels(),
        "partial date redraw left stale pixels"
    );
    log.take();
    let colors = c.colors();
    let allocation = colors.widget().allocation();
    let round = surface.borrow().pixels().to_vec();
    colors.set_shape(SwatchShape::Square)?;
    check_update("colors", 1)?;
    assert_eq!(colors.widget().allocation(), allocation);
    assert!(round != surface.borrow().pixels());
    colors.set_shape(SwatchShape::Square)?;
    settle()?;
    assert!(log.take().is_empty());
    colors.set_shape(SwatchShape::Round)?;
    check_update("colors", 1)?;
    assert!(round == surface.borrow().pixels());
    colors.set_plus_position(PlusPosition::Left)?;
    settle()?;
    let moved = log.take();
    assert!(moved.iter().any(|(name, _)| *name == "colors"), "{moved:?}");
    assert!(
        moved
            .iter()
            .all(|(name, rect)| matches!(*name, "colors" | "window") && *rect != dims.bounds()),
        "{moved:?}"
    );
    assert!(round != surface.borrow().pixels());
    colors.set_plus_position(PlusPosition::Left)?;
    settle()?;
    assert!(log.take().is_empty());
    colors.set_plus_position(PlusPosition::Right)?;
    settle()?;
    assert!(round == surface.borrow().pixels());
    log.take();
    c.colors().select(2)?;
    check_update("colors", 2)?;
    c.details().get_buffer().set_text("Agenda")?;
    check_update("notes", 1)?;
    c.save_entry()?;
    check_update("days", 1)?;
    let prompt = c.request_delete()?.unwrap();
    settle()?;
    assert!(log.take().is_empty());
    click(&prompt, ResponseId::CANCEL)?;
    settle()?;
    assert!(log.take().is_empty());
    assert!(!clock.drive_at(clock.get_frame_time()? + 1_000_000)?);
    assert!(log.take().is_empty());
    root.destroy();
    Ok(())
}

#[test]
fn event_color_fills_the_day_badge_even_when_selected() -> Result {
    let (c, win) = setup()?;
    let scale = ScaleFactor::new(1, 1)?;
    for selected in [true, false] {
        c.select_day(if selected { DAY.day } else { 24 })?;
        let render = |color| -> Result<_> {
            c.set_entry(
                DAY,
                CalendarEntry {
                    details: String::new(),
                    color: GdkRgba::parse(color)?,
                    reminder_minutes: None,
                },
            )?;
            Ok(win.render_offscreen_surface(820, 520, scale)?)
        };
        let red = render("#ff0000")?;
        let blue = render("#0000ff")?;
        let grid = c.grid().widget().allocation();
        let mut tinted = 0;
        for y in grid.y..grid.y + grid.height {
            for x in grid.x..grid.x + grid.width {
                let r = red.pixel(x as u32, y as u32).unwrap();
                let b = blue.pixel(x as u32, y as u32).unwrap();
                if r.red > b.red && b.blue > r.blue && r.red - b.red < 128 {
                    tinted += 1;
                }
            }
        }
        // A soft, cell-sized fill changes an area far larger than a dot.
        assert!((1000..3000).contains(&tinted), "tinted pixels {tinted}");
    }
    win.widget().destroy();
    Ok(())
}
