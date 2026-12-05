//! Module: hex_toolkit.tests.verify_gtk.s06.widget
//! Purpose: Sweep GtkWidget and GtkCalendar leftovers against GTK 3.24: calendar navigation class
//! handlers through key events in every phase, redraw-on-allocate and the parent's
//! reallocate-redraws flag by the draws they cause, render_icon(_pixbuf) of a default stock id
//! at edge sizes, a modified font once settled, the legacy default style, and
//! adjust_baseline_request at edge baselines.
//! Created: 2026-12-01
//! Architecture: probes/widget6.out (V/probes/gtk3-s06/widget6.c). Key events go through
//! WidgetState::event, GTK's gtk_widget_event; draws are logged by draw handlers on a horizontal
//! container ("F") and its children A and B (B 100 px away by its start margin).

use crate::fixture::on_scenario_stack;
use crate::gtk_s06_support::{Closer, Log, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::calendar::{Calendar, CalendarClass, CalendarDate};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::container::Container;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::icon_set::{IconFactory, IconRenderServices, IconSet, IconSize, IconSizes};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_attributes::TextFontDescriptionValue;
use hex_toolkit::widget::{WidgetClass, WidgetState};
use hex_toolkit::widget_layout::{
    WidgetAlignment, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutError,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/widget6.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
/// The probe's settles: placing the redraw scene, one allocation or redraw, a font write.
const REDRAW_PLACE: Duration = Duration::from_millis(300);
const REDRAW_QUIET: Duration = Duration::from_millis(100);
const REDRAW_ALLOC: Duration = Duration::from_millis(150);
const FONT_SETTLE: Duration = Duration::from_millis(60);
const KEY_DOWN: u32 = 0xff54;
const KEY_LEFT: u32 = 0xff51;
const CONTROL_MASK: u32 = 1 << 2;
const PANGO_SCALE: i32 = 1024;
const REDRAW_WIDTH: i32 = 200;
const REDRAW_HEIGHT: i32 = 120;
const CHILD_SIDE: i32 = 40;
const FAR_MARGIN: i16 = 100;
const STOCK: &str = "s06-red";
const UNREGISTERED: IconSize = IconSize(100);
/// Terminal destroy: a destroyed widget refuses render_icon(_pixbuf) (its style context is
/// retired); GTK's disposed widget still renders. Error results print as GTK's critical "null".
const DESTROYED_ICON: &str = "null|crit=1|null|crit=1";
/// GTK warns about an unregistered icon size and renders a 24x24 fallback; HexTk refuses the
/// size (misuse GTK only warns about, k04 lesson).
const UNREGISTERED_ICON: &str = "null|crit=1|null|crit=1";
/// gtk_widget_get_default_style after the default display closed crashes GTK 3.24 (probe row
/// "crash"); HexTk answers its screenless fallback, the same style each time.
const CLOSED_DEFAULT_STYLE: &str = "null=0 same_as_open=0 same_twice=1 crit=0";

fn calendar() -> Calendar {
    let date = CalendarDate {
        year: 2024,
        month: 4,
        day: 15,
    };
    Calendar::with_date(date, 0).expect("the calendar builds")
}

fn date(c: &Calendar) -> String {
    let d = c.date();
    format!("{}-{}-{}", d.year, d.month, d.day)
}

struct LoggingCalendar(Log);

impl LoggingCalendar {
    fn log(&self, name: &str, c: &Calendar) {
        self.0.push(format!("vf:{name}@{}", date(c)));
    }
}

impl CalendarClass for LoggingCalendar {
    fn day_selected(&self, c: &Calendar) {
        self.log("day-selected", c);
    }

    fn month_changed(&self, c: &Calendar) {
        self.log("month-changed", c);
    }

    fn next_month(&self, c: &Calendar) {
        self.log("next-month", c);
    }

    fn next_year(&self, c: &Calendar) {
        self.log("next-year", c);
    }

    fn prev_month(&self, c: &Calendar) {
        self.log("prev-month", c);
    }

    fn prev_year(&self, c: &Calendar) {
        self.log("prev-year", c);
    }
}

fn ctrl_key(keyval: u32) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 0,
            state: CONTROL_MASK,
            keyval,
            hardware_keycode: 0,
            group: 0,
            is_modifier: false,
            text: Vec::new(),
        })
        .unwrap();
    event
}

#[test]
fn calendar_navigation_class_handlers_follow_key_events_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("calendar next-year/prev-month by key in every phase");
        let phases = [
            Phase::Unrealized,
            Phase::Mapped,
            Phase::Hidden,
            Phase::Destroyed,
        ];
        for phase in phases {
            for (name, keyval) in [("next year", KEY_DOWN), ("prev month", KEY_LEFT)] {
                let log = Log::default();
                let c = calendar();
                c.set_class(Some(Rc::new(LoggingCalendar(log.clone()))));
                let _placed = scene.place(&OwnedWidget::new(c.clone()), phase);
                scene.settle_for(SETTLE);
                log.take();
                let handled = c.widget().event(&ctrl_key(keyval));
                scene.settle_for(SETTLE);
                let key = format!("cal|{} {name}", phase.label());
                let want = table.want(&key);
                let want = want.rsplit_once("|ret=").map_or(want, |(head, _)| head);
                let got = format!("{}|{}", log.take(), date(&c));
                sweep.check(&key, "log and date", got.as_str(), want);
                sweep.check(&key, "handled", u8::from(handled), table_ret(&table, &key));
            }
        }
        sweep.finish();
    });
}

fn table_ret(table: &ProbeTable, key: &str) -> u8 {
    let want = table.want(key);
    let ret = want.rsplit_once("|ret=").map_or("", |(_, tail)| tail);
    ret.split(' ').next().unwrap_or_default().parse().unwrap()
}

struct Redraw {
    window: Option<hex_toolkit::window::Window>,
    container: Container,
    a: WidgetState,
    log: Log,
}

impl Redraw {
    fn build(scene: &Scene, phase: Phase, a_redraws: bool, parent_redraws: bool) -> Self {
        let log = Log::default();
        let container = Container::new(BoxOrientation::Horizontal);
        let (a, b) = (WidgetState::new(), WidgetState::new());
        for child in [&a, &b] {
            child.set_size_request(CHILD_SIDE, CHILD_SIDE).unwrap();
        }
        b.set_margin_start(FAR_MARGIN).unwrap();
        container.add(&OwnedWidget::new(a.clone())).unwrap();
        container.add(&OwnedWidget::new(b.clone())).unwrap();
        a.show().unwrap();
        b.show().unwrap();
        a.set_redraw_on_allocate(a_redraws).unwrap();
        container.set_reallocate_redraws(parent_redraws);
        for (widget, name) in [(&container.widget(), "F"), (&a, "A"), (&b, "B")] {
            let sink = log.clone();
            widget
                .connect_draw(move |_| {
                    sink.push(name);
                    false
                })
                .unwrap();
        }
        let window = scene.window();
        window
            .set_default_size(REDRAW_WIDTH, REDRAW_HEIGHT)
            .unwrap();
        window
            .set_child(Some(&OwnedWidget::new(container.clone())))
            .unwrap();
        container.widget().show().unwrap();
        if phase != Phase::Unrealized {
            window.widget().show().unwrap();
            assert!(scene.settle_until(|| a.get_mapped()), "A maps");
        }
        scene.settle_for(REDRAW_PLACE);
        // The probe's warm-up: one redraw of B before the measured steps (HexTk repaints the
        // whole window on its first damage frame after mapping; not a redraw-on-allocate row).
        let _ = b.queue_draw();
        scene.settle_for(REDRAW_ALLOC);
        match phase {
            Phase::Hidden => container.widget().hide().unwrap(),
            Phase::Destroyed => container.widget().destroy(),
            _ => {}
        }
        scene.settle_for(REDRAW_QUIET);
        log.take();
        Self {
            window: Some(window),
            container,
            a,
            log,
        }
    }

    fn allocate(&self, scene: &Scene, x: i32, width: i32) -> String {
        let _ = self.a.size_allocate(GdkRectangle {
            x,
            y: 0,
            width,
            height: CHILD_SIDE,
        });
        scene.settle_for(REDRAW_ALLOC);
        self.log.take()
    }
}

impl Drop for Redraw {
    fn drop(&mut self) {
        if let Some(window) = self.window.take() {
            window.widget().destroy();
        }
    }
}

#[test]
fn redraw_on_allocate_and_reallocate_redraws_cause_the_draws_gtk_does() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("redraw on allocate");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let s = Redraw::build(&scene, Phase::Mapped, true, false);
        rows.check("redraw|mapped default resize", s.allocate(&scene, 0, 50));
        rows.check("redraw|mapped default same", s.allocate(&scene, 0, 50));
        rows.check("redraw|mapped default move", s.allocate(&scene, 10, 50));
        s.a.set_redraw_on_allocate(false).unwrap();
        rows.check("redraw|mapped off resize", s.allocate(&scene, 10, 60));
        rows.check("redraw|mapped off move", s.allocate(&scene, 20, 60));
        s.a.set_redraw_on_allocate(false).unwrap();
        rows.check("redraw|mapped off twice resize", s.allocate(&scene, 20, 70));
        s.a.set_redraw_on_allocate(true).unwrap();
        rows.check("redraw|mapped on again resize", s.allocate(&scene, 20, 50));
        s.a.set_redraw_on_allocate(false).unwrap();
        s.container.set_reallocate_redraws(true);
        rows.check("redraw|mapped parent resize", s.allocate(&scene, 20, 60));
        rows.check("redraw|mapped parent same", s.allocate(&scene, 20, 60));
        rows.check("redraw|mapped parent move", s.allocate(&scene, 30, 60));
        s.container.set_reallocate_redraws(true);
        let key = "redraw|mapped parent twice resize";
        rows.check(key, s.allocate(&scene, 30, 70));
        s.container.set_reallocate_redraws(false);
        rows.check(
            "redraw|mapped parent off resize",
            s.allocate(&scene, 30, 50),
        );
        drop(s);
        let s = Redraw::build(&scene, Phase::Mapped, false, false);
        rows.check("redraw|preset off resize", s.allocate(&scene, 0, 50));
        drop(s);
        let s = Redraw::build(&scene, Phase::Mapped, false, true);
        rows.check("redraw|preset parent resize", s.allocate(&scene, 0, 50));
        drop(s);
        for phase in [Phase::Unrealized, Phase::Hidden, Phase::Destroyed] {
            let s = Redraw::build(&scene, phase, true, false);
            let refused = s.a.set_redraw_on_allocate(false).is_err();
            s.container.set_reallocate_redraws(true);
            let draws = s.allocate(&scene, 0, 50);
            let key = format!("redraw|{} set and resize", phase.label());
            let want = table.want(&key);
            let want_draws = want.split('|').next().unwrap_or_default();
            rows.sweep.check(&key, "draws", draws.as_str(), want_draws);
            // Terminal destroy: the destroyed A refuses the write GTK's disposed widget takes.
            let want_refused = phase == Phase::Destroyed;
            rows.sweep.check(&key, "refused", refused, want_refused);
            if phase == Phase::Hidden {
                s.container.widget().show().unwrap();
                scene.settle_for(REDRAW_PLACE);
                s.log.take();
                let draws = s.allocate(&scene, 0, 60);
                rows.check("redraw|hidden shown again resize", draws);
            }
        }
        sweep.finish();
    });
}

fn red_pixels() -> Arc<ImagePixels> {
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(4, 3).unwrap(), red).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn shown<E>(result: Result<Option<Arc<ImagePixels>>, E>) -> String {
    match result {
        Ok(Some(pixels)) => {
            let side = pixels.dimensions();
            format!("{}x{}|crit=0", side.width(), side.height())
        }
        Ok(None) => "null|crit=0".to_owned(),
        Err(_) => "null|crit=1".to_owned(),
    }
}

#[test]
fn render_icon_and_render_icon_pixbuf_take_default_stock_ids_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("render_icon and render_icon_pixbuf");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let sizes = IconSizes::new();
        let services = IconRenderServices::new(&sizes, None);
        let cases = [
            ("menu", STOCK, IconSize::MENU),
            ("dialog", STOCK, IconSize::DIALOG),
            ("natural", STOCK, IconSize::NATURAL),
            ("invalid size", STOCK, IconSize::INVALID),
            ("unregistered size", STOCK, UNREGISTERED),
            ("unknown id", "s06-none", IconSize::MENU),
            ("empty id", "", IconSize::MENU),
        ];
        let phases = [
            Phase::Unrealized,
            Phase::Mapped,
            Phase::Hidden,
            Phase::Destroyed,
        ];
        for phase in phases {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            scene.settle_for(SETTLE);
            let factory = widget.get_style_context().ok().map(|context| {
                let defaults = context.icon_factories();
                let factory = IconFactory::new(&defaults);
                factory
                    .add(STOCK, &IconSet::new_from_pixbuf(red_pixels()))
                    .unwrap();
                factory.add_default(&defaults);
                (factory, defaults)
            });
            for (name, id, size) in cases {
                let key = format!("icon|{} {name}", phase.label());
                let got = format!(
                    "{}|{}",
                    shown(widget.render_icon_pixbuf(id, size, &services)),
                    shown(widget.render_icon(id, size, Some("s06-detail"), &services))
                );
                if phase == Phase::Destroyed {
                    rows.check_named(&key, got, DESTROYED_ICON);
                } else if name == "unregistered size" {
                    rows.check_named(&key, got, UNREGISTERED_ICON);
                } else {
                    rows.check(&key, got);
                }
            }
            if let Some((factory, defaults)) = factory {
                factory.remove_default(&defaults);
            }
        }
        sweep.finish();
    });
}

fn font(widget: &WidgetState, default: &Option<String>) -> String {
    let snapshot = widget
        .get_pango_context()
        .ok()
        .and_then(|context| context.snapshot().ok());
    let Some(font) = snapshot.and_then(|snapshot| snapshot.font.clone()) else {
        return "none".to_owned();
    };
    let text = format!(
        "{},{}",
        font.family.as_deref().unwrap_or("null"),
        font.size / PANGO_SCALE
    );
    if Some(&text) == default.as_ref() {
        "default".to_owned()
    } else {
        text
    }
}

fn font_rows(phases: &[Phase], title: &str) {
    let phases = phases.to_vec();
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new(&title);
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let sized = TextFontDescriptionValue::from_string("Serif 17").unwrap();
        let bold = TextFontDescriptionValue::from_string("Monospace Bold 9").unwrap();
        for phase in phases {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            scene.settle_for(SETTLE);
            let default = Some(font(&widget, &None));
            let steps = [
                ("modify settled", Some(&sized)),
                ("replace settled", Some(&bold)),
                ("reset settled", None),
            ];
            for (step, value) in steps {
                widget.modify_font(value).unwrap();
                scene.settle_for(FONT_SETTLE);
                let key = format!("font|{} {step}", phase.label());
                rows.check(&key, font(&widget, &default));
            }
        }
        sweep.finish();
    });
}

#[test]
fn a_modified_font_reaches_the_pango_context_of_a_mapped_widget_once_settled_like_gtk() {
    font_rows(&[Phase::Mapped], "modify_font settled, mapped");
}

#[test]
#[ignore = "open: GTK applies a modified font only at the next style validation of a shown, \
            anchored widget (an unrealized widget keeps its default font, a hidden one keeps the \
            font it had when hidden); HexTk updates the pango context at once (widget/style.rs, \
            the other job's file)"]
fn a_modified_font_waits_for_style_validation_off_screen_like_gtk() {
    font_rows(
        &[Phase::Unrealized, Phase::Hidden],
        "modify_font settled, off screen",
    );
}

#[test]
fn the_legacy_default_style_is_one_context_backed_style_per_screen_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let closer = Closer::new(&scene);
        let mut sweep = Sweep::new("get_default_style");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let defaults = scene.runtime().legacy_style_defaults();
        let (a, b) = (defaults.get_default_style(), defaults.get_default_style());
        rows.check(
            "defstyle|twice",
            format!(
                "same={} context={}",
                u8::from(a.shares_style_with(&b)),
                u8::from(a.has_context())
            ),
        );
        let widget = WidgetState::new();
        let placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
        drop(placed);
        let again = defaults.get_default_style();
        rows.check(
            "defstyle|after widget destroyed",
            format!("same={}", u8::from(again.shares_style_with(&a))),
        );
        drop(closer);
        let (b, c) = (defaults.get_default_style(), defaults.get_default_style());
        let got = format!(
            "null=0 same_as_open={} same_twice={} crit=0",
            u8::from(b.shares_style_with(&a)),
            u8::from(b.shares_style_with(&c))
        );
        rows.check_named("defstyle|display closed", got, CLOSED_DEFAULT_STYLE);
        sweep.finish();
    });
}

struct BaselineWidget {
    log: Log,
    baselines: Cell<(i32, i32)>,
}

struct Base;

impl WidgetClass for Base {}

impl WidgetClass for BaselineWidget {
    fn get_preferred_width(&self, _widget: &WidgetState) -> WidgetAxisSize {
        WidgetAxisSize {
            minimum: 10,
            natural: 20,
        }
    }

    fn get_preferred_height(&self, _widget: &WidgetState) -> WidgetAxisSize {
        WidgetAxisSize {
            minimum: 5,
            natural: 8,
        }
    }

    fn has_baseline_support(&self, _widget: &WidgetState) -> bool {
        true
    }

    fn get_preferred_height_and_baseline_for_width(
        &self,
        widget: &WidgetState,
        _width: i32,
    ) -> (WidgetAxisSize, WidgetBaselines) {
        let (minimum, natural) = self.baselines.get();
        (
            self.get_preferred_height(widget),
            WidgetBaselines { minimum, natural },
        )
    }

    fn adjust_baseline_request(
        &self,
        widget: &WidgetState,
        baselines: WidgetBaselines,
    ) -> Result<WidgetBaselines, WidgetLayoutError> {
        self.log
            .push(format!("in({},{})", baselines.minimum, baselines.natural));
        let out = Base.adjust_baseline_request(widget, baselines)?;
        self.log
            .push(format!("out({},{})", out.minimum, out.natural));
        Ok(out)
    }
}

/// Open deviation (ignored test below): GTK adjusts a negative baseline pair other than -1.
const NEGATIVE_BASELINE: &str = "negative";

#[test]
fn adjust_baseline_request_takes_absent_and_partial_baselines_like_gtk() {
    baseline_rows(false);
}

#[test]
fn adjust_baseline_request_takes_negative_baselines_like_gtk() {
    baseline_rows(true);
}

fn baseline_rows(negative: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("adjust_baseline_request edges");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let cases: [(&str, i32, i32, i16, i32); 9] = [
            ("normal", 3, 4, 2, -1),
            ("absent", -1, -1, 2, -1),
            ("negative", -5, -3, 2, -1),
            ("min only", 3, -1, 2, -1),
            ("nat only", -1, 4, 2, -1),
            ("zero", 0, 0, 2, -1),
            ("height request", 3, 4, 2, 30),
            ("height request absent", -1, -1, 2, 30),
            ("no margin", 3, 4, 0, -1),
        ];
        for (name, minimum, natural, margin, height) in cases {
            if (name == NEGATIVE_BASELINE) != negative {
                continue;
            }
            let log = Log::default();
            let class = Rc::new(BaselineWidget {
                log: log.clone(),
                baselines: Cell::new((minimum, natural)),
            });
            let widget = WidgetState::with_class(class);
            widget.set_margin_top(margin).unwrap();
            widget
                .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Baseline)
                .unwrap();
            widget.set_size_request(-1, height).unwrap();
            widget.show().unwrap();
            log.take();
            let got = match widget.get_preferred_height_and_baseline_for_width(30) {
                Ok((size, base)) => format!(
                    "{}|{},{}|{},{}",
                    log.take(),
                    size.minimum,
                    size.natural,
                    base.minimum,
                    base.natural
                ),
                Err(error) => format!("error {error}"),
            };
            rows.check(&format!("baseline|{name}"), got);
            widget.destroy();
        }
        sweep.finish();
    });
}
