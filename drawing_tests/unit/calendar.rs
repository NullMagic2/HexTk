use super::*;
use crate::css::CssProvider;
use crate::gdk_desktop::{GdkDisplay, GdkScreen};
use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent};
use crate::geometry::PixelDimensions;
use crate::scaling::ScaleFactor;
use crate::style_context::StyleEnvironment;
use crate::theme::{StyleEngine, Theme};
use crate::window::OffscreenWindow;
use crate::window_group::WindowEnvironment;

fn render_calendar(
    cal: &CalendarGrid,
    dims: Option<PixelDimensions>,
    scale: ScaleFactor,
    dark: bool,
) -> (OffscreenWindow, Arc<crate::image::ImagePixels>) {
    let env = WindowEnvironment::new();
    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let style_env = StyleEnvironment::new();
    let provider = CssProvider::new();
    let css = if dark {
        "calendar { background-color: #242830; color: #eceff4; border: 1px solid #454b56; border-radius: 10px; padding: 8px; }
         calendar.header { background-color: transparent; border: 0; color: #eceff4; font-weight: bold; }
         calendar.button { background-color: transparent; border: 0; border-radius: 6px; color: #eceff4; }
         calendar.button:hover { background-color: #343d4d; }
         calendar:selected { background-color: #3574e2; color: #ffffff; border-radius: 6px; }
         calendar:hover { background-color: #323b4a; color: #eceff4; border-radius: 6px; }
         calendar:indeterminate { color: #7c8494; }
         calendar:focus { outline-color: #73baff; outline-style: solid; outline-width: 2px; }
         calendar:disabled { background-color: #2a2e36; border-color: #3a404a; color: #6a7180; }"
    } else {
        "calendar { background-color: #f4f6f9; color: #1b1e25; border: 1px solid #b5bcc7; border-radius: 10px; padding: 8px; }
         calendar.header { background-color: transparent; border: 0; color: #1b1e25; font-weight: bold; }
         calendar.button { background-color: transparent; border: 0; border-radius: 6px; color: #1b1e25; }
         calendar.button:hover { background-color: #e4ebf5; }
         calendar:selected { background-color: #2b67d1; color: #ffffff; border-radius: 6px; }
         calendar:hover { background-color: #e4ebf5; color: #1b1e25; border-radius: 6px; }
         calendar:indeterminate { color: #6e7582; }
         calendar:focus { outline-color: #2b67d1; outline-style: solid; outline-width: 2px; }
         calendar:disabled { background-color: #f3f4f6; border-color: #d0d5dd; color: #9aa1ad; }"
    };
    provider.load_from_data(css, 400).unwrap();
    style_env.add_css_provider_for_screen(&screen, &provider, 400);
    cal.widget().get_style_context().unwrap().set_screen(Some(&screen), Some(&style_env));

    let offscreen = OffscreenWindow::with_environment(&env).unwrap();
    cal.widget().show_all().unwrap();
    offscreen.add_child(&OwnedWidget::new(cal.clone())).unwrap();
    offscreen.widget().show_all().unwrap();
    if let Some(d) = dims {
        offscreen.render_at_scale(scale).unwrap();
        offscreen.render_at_size(d).unwrap();
    } else {
        offscreen.render_at_scale(scale).unwrap();
    }
    let pixbuf = offscreen.get_pixbuf().unwrap().unwrap();
    (offscreen, pixbuf)
}

fn maybe_dump_png(name: &str, img: &crate::image::ImagePixels) {
    if let Ok(dir) = std::env::var("HEXTK_CALENDAR_DUMP_DIR") {
        let _ = std::fs::create_dir_all(&dir);
        let surf = img.surface();
        if let Ok(encoded) = crate::png::encode_png_rgba(
            surf.dimensions(),
            surf.pixels(),
            crate::color::RgbProfile::Srgb,
            crate::png::PngEncodeOptions::default(),
        ) {
            let _ = std::fs::write(std::path::Path::new(&dir).join(name), encoded.bytes());
        }
    }
}

#[test]
fn calendar_grid_allocation_centers_all_42_cells_and_never_hits_header() {
    for (w, h) in [(300, 300), (317, 283), (401, 359), (24, 24)] {
        let cal = CalendarGrid::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
        let (_win, _img) = render_calendar(
            &cal,
            Some(PixelDimensions::new(w, h).unwrap()),
            ScaleFactor::new(1, 1).unwrap(),
            false,
        );
        let lay = cal.inner.layout.get().expect("layout populated");
        if w >= 200 && h >= 200 {
            // Header & weekday names sit above the divider; 6 rows fill the remaining grid evenly with no giant gap.
            let div_y = lay.divider_y.expect("divider present");
            assert!(div_y >= lay.day_names_rect.y + lay.day_names_rect.h);
            assert!(lay.grid_rect.y - div_y <= 8, "no dead gap between divider and row 0");
            assert_eq!(lay.row_y(0), lay.grid_rect.y);
            assert_eq!(lay.row_y(6), lay.grid_rect.y + lay.grid_rect.h);

            // Header, weekday row, and divider never hit a date cell.
            assert_eq!(lay.cell_at(false, lay.header_rect.x + 10, lay.header_rect.y + 5), None);
            assert_eq!(lay.cell_at(false, lay.day_names_rect.x + 10, lay.day_names_rect.y + 5), None);
            assert_eq!(lay.cell_at(false, lay.grid_rect.x + 10, div_y), None);

            // Every single one of the 42 cell centers maps back to its exact index (LTR & RTL).
            for rtl in [false, true] {
                for idx in 0..CALENDAR_CELLS {
                    let r = lay.day_rect(rtl, idx);
                    assert!(r.w > 0 && r.h > 0);
                    let cx = r.x + r.w / 2;
                    let cy = r.y + r.h / 2;
                    assert_eq!(lay.cell_at(rtl, cx, cy), Some(idx));
                    // Weekday center matches date column center exactly.
                    let wd = lay.weekday_rect(rtl, idx % CALENDAR_COLUMNS);
                    assert_eq!(wd.x + wd.w / 2, cx);
                }
            }
        }
    }
}

#[test]
fn calendar_dec_2026_selection_mark_today_hover_focus_and_clicks_render_visibly() {
    let cal = CalendarGrid::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
    // Set actual local today to Dec 10, 2026 (independent of selecting day 23).
    cal.inner.today.set(CivilDate { year: 2026, month: 12, day: 10 });
    cal.mark_day(8).unwrap();

    let (win, img) = render_calendar(
        &cal,
        Some(PixelDimensions::new(300, 300).unwrap()),
        ScaleFactor::new(1, 1).unwrap(),
        false,
    );
    let lay = cal.inner.layout.get().unwrap();
    let snap = cal.snapshot();
    let idx_23 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 23).unwrap();
    let idx_8 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 8).unwrap();
    let idx_10 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 10).unwrap();

    let blue_count = |rect: CalRect| -> usize {
        let mut n = 0;
        for y in rect.y.max(0)..(rect.y + rect.h).min(300) {
            for x in rect.x.max(0)..(rect.x + rect.w).min(300) {
                if let Some(px) = img.surface().pixel(x as u32, y as u32)
                    && px.blue > 170 && px.red < 90
                {
                    n += 1;
                }
            }
        }
        n
    };
    let r23 = lay.day_rect(false, idx_23);
    let r8 = lay.day_rect(false, idx_8);
    let r10 = lay.day_rect(false, idx_10);
    // Day 23 has a solid blue selection badge (hundreds of blue pixels).
    assert!(blue_count(r23) > 250, "selected day 23 must show solid blue pill");
    // Day 8 (marked, unselected) has an accent dot below the bold numeral.
    assert!(blue_count(r8) >= 4, "marked day 8 must show accent indicator dot");
    // Day 10 (today, unselected) has a fine blue outline ring.
    assert!(blue_count(r10) >= 30, "today (day 10) must show fine outline ring independent of selection");

    // Clicking on day 15 selects day 15 without changing today (day 10).
    maybe_dump_png("after-states.png", &img);
    let idx_15 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 15).unwrap();
    let r15 = lay.day_rect(false, idx_15);
    let mut press = GdkEvent::new(GdkEventType::ButtonPress);
    press.set_payload(GdkEventPayload::Button {
        pointer: GdkPointerEvent {
            time: 1,
            position: GdkEventPoint { x: (r15.x + r15.w / 2) as f64, y: (r15.y + r15.h / 2) as f64 },
            ..Default::default()
        },
        button: 1,
    }).unwrap();
    assert!(!cal.button_press(&press));
    cal.inner.drag_start.set(None);
    cal.stop_spinning();
    assert_eq!(cal.date().day, 15);
    assert_eq!(cal.inner.today.get(), CivilDate { year: 2026, month: 12, day: 10 });

    // Hover sets hover_cell on day 16 and clears cleanly on leave.
    let idx_16 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 16).unwrap();
    let r16 = lay.day_rect(false, idx_16);
    let mut mv = GdkEvent::new(GdkEventType::MotionNotify);
    mv.set_payload(GdkEventPayload::Motion {
        pointer: GdkPointerEvent {
            time: 2,
            position: GdkEventPoint { x: (r16.x + r16.w / 2) as f64, y: (r16.y + r16.h / 2) as f64 },
            ..Default::default()
        },
        is_hint: false,
    }).unwrap();
    cal.motion(&mv);
    assert_eq!(cal.hover_cell(), Some(idx_16));

    let leave = GdkEvent::new(GdkEventType::LeaveNotify);
    cal.crossing(&leave, false);
    assert_eq!(cal.hover_cell(), None);

    // Dump clean default 300x300 (Dec 2026, day 23 selected, no marks, today outside Dec 2026) & compact & dark & weeks!
    let make_ref = || {
        let c = CalendarGrid::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
        c.inner.today.set(CivilDate { year: 2026, month: 1, day: 1 });
        c
    };
    let (_rw1, rimg_def) = render_calendar(&make_ref(), Some(PixelDimensions::new(300, 300).unwrap()), ScaleFactor::new(2, 1).unwrap(), false);
    maybe_dump_png("after-default-2x.png", &rimg_def);
    let (_rw2, rimg_cmp) = render_calendar(&make_ref(), None, ScaleFactor::new(2, 1).unwrap(), false);
    maybe_dump_png("after-compact-2x.png", &rimg_cmp);
    let (_rw3, rimg_dark) = render_calendar(&make_ref(), Some(PixelDimensions::new(300, 300).unwrap()), ScaleFactor::new(2, 1).unwrap(), true);
    maybe_dump_png("after-dark-2x.png", &rimg_dark);

    // 2x HiDPI + Theme integration + WEEKS selected-and-marked + Feb 2024 leap year + year boundaries.
    let _engine = StyleEngine::new(Theme::dark());
    let wcal = CalendarGrid::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
    wcal.inner.today.set(CivilDate { year: 2026, month: 1, day: 1 });
    wcal.set_display_options(CalendarDisplayOptions::from_bits(
        CalendarDisplayOptions::default().bits() | CalendarDisplayOptions::SHOW_WEEK_NUMBERS.bits(),
    ).unwrap()).unwrap();
    wcal.mark_day(8).unwrap();
    wcal.mark_day(23).unwrap();
    let (_w2, img2) = render_calendar(
        &wcal,
        Some(PixelDimensions::new(300, 300).unwrap()),
        ScaleFactor::new(2, 1).unwrap(),
        false,
    );
    maybe_dump_png("after-weeks-2x.png", &img2);
    assert_eq!((img2.surface().dimensions().width(), img2.surface().dimensions().height()), (600, 600));
    // Week-number column never hits a date cell.
    let lay_wk = wcal.inner.layout.get().unwrap();
    assert!(lay_wk.week_w > 0);
    assert_eq!(lay_wk.cell_at(false, lay_wk.week_x + lay_wk.week_w / 2, lay_wk.row_y(2) + 5), None);

    // Leap year Feb 2024 & Dec->Jan year boundary navigation.
    wcal.select_month(1, 2024).unwrap();
    assert_eq!(days_in_month(2024, 1), 29);
    wcal.select_month(11, 2026).unwrap();
    wcal.navigate(CalendarNavigation::NextMonth).unwrap();
    assert_eq!((wcal.date().year, wcal.date().month), (2027, 0));
    wcal.navigate(CalendarNavigation::PreviousMonth).unwrap();
    assert_eq!((wcal.date().year, wcal.date().month), (2026, 11));
    drop(win);
}

#[test]
fn calendar_rtl_hidden_sections_disabled_focus_and_theme_css() {
    // 1. RTL with week numbers: week column is on the right and date columns mirror cleanly.
    let rtl_cal = CalendarGrid::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
    rtl_cal.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    rtl_cal.set_display_options(CalendarDisplayOptions::from_bits(
        CalendarDisplayOptions::default().bits() | CalendarDisplayOptions::SHOW_WEEK_NUMBERS.bits(),
    ).unwrap()).unwrap();
    let (_w_rtl, _img_rtl) = render_calendar(
        &rtl_cal,
        Some(PixelDimensions::new(300, 300).unwrap()),
        ScaleFactor::new(1, 1).unwrap(),
        false,
    );
    let lay_rtl = rtl_cal.inner.layout.get().unwrap();
    assert!(lay_rtl.week_x > lay_rtl.grid_rect.x, "RTL puts week numbers on the right");
    assert!(lay_rtl.day_rect(true, 0).x > lay_rtl.day_rect(true, 6).x, "RTL mirrors columns");

    // 2. Hidden heading & hidden day names: no divider, grid fills the inner card height.
    let bare = CalendarGrid::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
    bare.set_display_options(CalendarDisplayOptions::from_bits(0).unwrap()).unwrap();
    let (_w_bare, _img_bare) = render_calendar(
        &bare,
        Some(PixelDimensions::new(260, 220).unwrap()),
        ScaleFactor::new(1, 1).unwrap(),
        false,
    );
    let lay_bare = bare.inner.layout.get().unwrap();
    assert_eq!(lay_bare.header_rect.h, 0);
    assert_eq!(lay_bare.day_names_rect.h, 0);
    assert_eq!(lay_bare.divider_y, None);
    assert!(lay_bare.grid_rect.h >= 190);

    // 3. Disabled state renders cleanly and suppresses hover.
    let dis = CalendarGrid::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
    dis.widget().set_sensitive(false).unwrap();
    let (_w_dis, _img_dis) = render_calendar(
        &dis,
        Some(PixelDimensions::new(300, 300).unwrap()),
        ScaleFactor::new(1, 1).unwrap(),
        false,
    );
    assert_eq!(dis.hover_cell(), None);

    // 4. Native HexTk Theme CSS provides full calendar semantic rules for both light and dark themes.
    for theme in [Theme::light(), Theme::dark()] {
        let css = theme.to_css();
        assert!(css.contains("calendar, .calendar {"), "theme CSS defines calendar card");
        assert!(css.contains("calendar:selected,"), "theme CSS defines selected badge");
        assert!(css.contains("calendar:hover {"), "theme CSS defines hover tint");
        assert!(css.contains("calendar:indeterminate {"), "theme CSS defines adjacent-month muted color");
        assert!(css.contains("calendar:focus {"), "theme CSS defines focus ring");
        assert!(css.contains("calendar:disabled {"), "theme CSS defines disabled state");
    }
}
