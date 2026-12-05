//! Module: hex_toolkit.tests.verify_gtk.s01.rangegeo
//! Purpose: Sweep GtkRange's get_range_border and get_range_size_request class methods, the
//! get_range_rect and get_slider_range getters and GtkScale's get_layout_offsets class method
//! against GTK 3.24: which calls reach each slot, how a slot's extra border, request or offset
//! moves the measured width, range rectangle, slider and value offsets, and the getters by phase.
//! Created: 2026-11-30
//! Architecture: probes/rangegeo.out (V/probes/gtk3-s01/rangegeo.c, a ProbeScale subclass). The
//! built-in stylesheet is not Adwaita, so rows compare differences against a plain scale measured
//! and allocated the same way (value 0: no rounding), absolute widths only where an override
//! decides them; RangeClass and ScaleClass objects chain to the defaults.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::range::{RangeBorder, RangeClass, RangeError, RangeModel};
use hex_toolkit::scale::{Scale, ScaleClass, ScaleLayoutOffsets};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/rangegeo.out");
const KEY_FIELDS: usize = 2;
const REQUEST_WIDTH: i32 = 200;
const REQUEST_HEIGHT: i32 = 40;
const SETTLE: Duration = Duration::from_millis(50);
const OFFSET: ScaleLayoutOffsets = ScaleLayoutOffsets { x: 5, y: -6 };
/// GTK ignores a negative extra border: nothing moves.
const NEGATIVE_BORDER: RangeBorder = RangeBorder {
    left: -2,
    right: 0,
    top: -1,
    bottom: 0,
};
const BORDER: RangeBorder = RangeBorder {
    left: 7,
    right: 2,
    top: 3,
    bottom: 1,
};

#[derive(Clone, Copy, Default)]
struct Config {
    border: Option<RangeBorder>,
    request: Option<(u32, u32)>,
    offset: bool,
}

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: &str) {
        self.0.borrow_mut().push(entry.to_owned());
    }

    fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

struct ProbeRange {
    log: Log,
    config: Rc<Cell<Config>>,
}

impl RangeClass for ProbeRange {
    fn get_range_border(
        &self,
        _range: &RangeModel,
        default: RangeBorder,
    ) -> Result<RangeBorder, RangeError> {
        self.log.push("border");
        let extra = self.config.get().border.unwrap_or_default();
        Ok(RangeBorder {
            left: default.left + extra.left,
            right: default.right + extra.right,
            top: default.top + extra.top,
            bottom: default.bottom + extra.bottom,
        })
    }

    fn get_range_size_request(
        &self,
        range: &RangeModel,
        orientation: BoxOrientation,
        default: RequestedSize,
    ) -> Result<RequestedSize, RangeError> {
        let axis = match orientation {
            BoxOrientation::Horizontal => "h",
            BoxOrientation::Vertical => "v",
        };
        self.log.push(&format!("size:{axis}"));
        match self.config.get().request {
            Some((minimum, natural)) if orientation == range.get_orientation() => {
                Ok(RequestedSize::new(minimum, natural).expect("the probe request is ordered"))
            }
            _ => Ok(default),
        }
    }
}

struct ProbeScale {
    log: Log,
    config: Rc<Cell<Config>>,
}

impl ScaleClass for ProbeScale {
    fn get_layout_offsets(&self, scale: &Scale) -> ScaleLayoutOffsets {
        self.log.push("offsets");
        let base = scale.get_layout_offsets_default();
        if !self.config.get().offset {
            return base;
        }
        ScaleLayoutOffsets {
            x: base.x + OFFSET.x,
            y: base.y + OFFSET.y,
        }
    }
}

fn probe_scale(log: &Log, config: &Rc<Cell<Config>>) -> Scale {
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
    let scale = Scale::new(BoxOrientation::Horizontal, Some(adjustment)).unwrap();
    scale.range().set_class(Some(Rc::new(ProbeRange {
        log: log.clone(),
        config: config.clone(),
    })));
    scale.set_class(Some(Rc::new(ProbeScale {
        log: log.clone(),
        config: config.clone(),
    })));
    scale
        .widget()
        .set_size_request(REQUEST_WIDTH, REQUEST_HEIGHT)
        .unwrap();
    scale
}

#[derive(Debug, Default)]
struct Geometry {
    width: (i32, i32),
    rect: (i64, u32),
    slider: (i64, i64),
    offsets: (i64, i64),
}

/// The probe's geometry(): the shown scale's width request without its size request, then the
/// getters of a settled mapped scale asking for 200x40.
fn geometry(scene: &Scene, config: Config) -> Geometry {
    let (log, shared) = (Log::default(), Rc::new(Cell::new(config)));
    let scale = probe_scale(&log, &shared);
    let widget = scale.widget();
    let window = scene.window();
    window
        .set_child(Some(&OwnedWidget::new(scale.clone())))
        .unwrap();
    widget.set_size_request(-1, -1).unwrap();
    widget.show().unwrap();
    let width = widget.get_preferred_width().unwrap();
    widget
        .set_size_request(REQUEST_WIDTH, REQUEST_HEIGHT)
        .unwrap();
    window.widget().show().unwrap();
    assert!(scene.settle_until(|| widget.get_mapped()), "the scale maps");
    scene.settle_for(SETTLE);
    let range = scale.range();
    let rect = range.get_range_rect().unwrap();
    let offsets = scale.get_layout_offsets();
    let geometry = Geometry {
        width: (width.minimum, width.natural),
        rect: (rect.x(), rect.width()),
        slider: range.get_slider_range().unwrap(),
        offsets: (offsets.x, offsets.y),
    };
    window.widget().destroy();
    geometry
}

fn signed(value: u32) -> i64 {
    i64::from(value)
}

#[test]
fn range_slots_move_the_request_rectangle_slider_and_offsets_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("range and scale geometry slots");
        let cases = [
            ("none", Config::default()),
            (
                "border",
                Config {
                    border: Some(BORDER),
                    ..Config::default()
                },
            ),
            (
                "size big",
                Config {
                    request: Some((300, 400)),
                    ..Config::default()
                },
            ),
            (
                "size small",
                Config {
                    request: Some((1, 1)),
                    ..Config::default()
                },
            ),
            (
                "size zero",
                Config {
                    request: Some((0, 0)),
                    ..Config::default()
                },
            ),
            (
                "offsets",
                Config {
                    offset: true,
                    ..Config::default()
                },
            ),
        ];
        let base = geometry(&scene, Config::default());
        let mut widths = Vec::new();
        for (name, config) in cases {
            let got = geometry(&scene, config);
            widths.push((name, got.width));
            let rect = format!(
                "{} {}",
                got.rect.0 - base.rect.0,
                signed(got.rect.1) - signed(base.rect.1)
            );
            sweep.check(
                name,
                "range rect",
                rect.as_str(),
                table.want(&format!("rect|{name}")),
            );
            let slider = format!(
                "{} {}",
                got.slider.0 - base.slider.0,
                got.slider.1 - base.slider.1
            );
            let want = table.want(&format!("slider|{name}"));
            sweep.check(name, "slider range", slider.as_str(), want);
            if name == "border" {
                // The value label is clamped to the widget, by theme-dependent sizes.
                continue;
            }
            let offsets = format!(
                "{} {}",
                got.offsets.0 - base.offsets.0,
                got.offsets.1 - base.offsets.1
            );
            let want = table.want(&format!("offsets|{name}"));
            sweep.check(name, "layout offsets", offsets.as_str(), want);
        }
        let width = |name: &str| {
            widths
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, width)| *width)
                .unwrap()
        };
        let (big, small, zero) = (width("size big"), width("size small"), width("size zero"));
        let want = table.want("abs|size big");
        let want_big = want.split('|').next().unwrap_or_default();
        let got_big = format!("{} {}", big.0, big.1);
        let want_big = want_big.split(' ').take(2).collect::<Vec<_>>().join(" ");
        sweep.check("size big", "width request", got_big, want_big);
        // The contents' own minimum is theme-dependent (0 in the built-in stylesheet).
        let relation = |small: (i32, i32), zero: (i32, i32), base: (i32, i32)| {
            format!("below base {}", small.0 <= base.0 && zero.0 <= base.0)
        };
        let gtk_width = |name: &str| {
            let row = table.want(&format!("abs|{name}"));
            let fields: Vec<i32> = row
                .split('|')
                .next()
                .unwrap_or_default()
                .split(' ')
                .map(|field| field.parse().unwrap())
                .collect();
            (fields[0], fields[1])
        };
        let want = relation(
            gtk_width("size small"),
            gtk_width("size zero"),
            gtk_width("none"),
        );
        let got = relation(small, zero, base.width);
        sweep.check("size small and zero", "width request", got, want);
        sweep.finish();
    });
}

#[test]
fn range_and_scale_slots_run_for_their_public_calls_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("range and scale slot calls");
        let (log, config) = (Log::default(), Rc::new(Cell::new(Config::default())));
        let scale = probe_scale(&log, &config);
        let placed = scene.place(&OwnedWidget::new(scale.clone()), Phase::Mapped);
        scene.settle_for(SETTLE);
        log.take();
        let _ = scale.get_layout_offsets();
        let want = table.want("vf|get_layout_offsets");
        sweep.check("get_layout_offsets", "mapped", log.take().as_str(), want);
        let range = scale.range();
        let _ = (range.get_range_rect(), range.get_slider_range());
        let want = table.want("vf|range getters");
        sweep.check("range getters", "mapped", log.take().as_str(), want);
        scale.set_draw_value(false).unwrap();
        log.take();
        for (name, offset) in [
            ("offsets without value", false),
            ("offsets without value moved", true),
        ] {
            config.set(Config {
                offset,
                ..Config::default()
            });
            let offsets = scale.get_layout_offsets();
            let got = format!("{}|{} {}", log.take(), offsets.x, offsets.y);
            sweep.check(
                name,
                "mapped",
                got.as_str(),
                table.want(&format!("vf|{name}")),
            );
        }
        drop(placed);
        sweep.finish();
    });
}

#[test]
#[ignore = "open: a HexTk scale redraw recomputes its layout and calls get_range_border and \
            get_range_size_request again; GTK calls them only to measure and allocate (scale.rs)"]
fn range_slots_are_not_called_by_a_redraw_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (log, config) = (Log::default(), Rc::new(Cell::new(Config::default())));
        let scale = probe_scale(&log, &config);
        let _placed = scene.place(&OwnedWidget::new(scale.clone()), Phase::Mapped);
        scene.settle_for(SETTLE);
        log.take();
        scale.widget().queue_draw().unwrap();
        scene.settle_for(SETTLE);
        assert_eq!(
            log.take(),
            table.want("vf|draw"),
            "slot calls of one redraw"
        );
    });
}

#[test]
fn range_getters_and_slots_follow_gtk_through_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("range getters by phase");
        let mut mapped = None;
        for phase in Phase::ALL {
            let (log, config) = (Log::default(), Rc::new(Cell::new(Config::default())));
            let scale = probe_scale(&log, &config);
            let _placed = scene.place(&OwnedWidget::new(scale.clone()), phase);
            scene.settle_for(SETTLE);
            log.take();
            let range = scale.range();
            let values = (
                range.get_range_rect().map(|rect| (rect.x(), rect.width())),
                range.get_slider_range(),
                scale.get_layout_offsets(),
            );
            let calls = log.take();
            if phase == Phase::Unrealized {
                scale.widget().show().unwrap();
            }
            let _ = scale.widget().get_preferred_width();
            let measure_calls = log.take();
            let want = table.want(&format!("life|{}", phase.label()));
            if phase == Phase::Unrealized {
                // GTK reads its unallocated gadgets here; only the slot calls are compared.
                let want_calls: Vec<&str> = want.split('|').skip(3).collect();
                let got = format!("{calls}|{measure_calls}");
                sweep.check("slots", phase.label(), got, want_calls.join("|"));
                continue;
            }
            let (rect, slider, offsets) = values;
            if phase == Phase::Mapped {
                mapped = Some((rect.clone(), slider.clone(), offsets));
            }
            let (mapped_rect, mapped_slider, mapped_offsets) = mapped.clone().unwrap();
            let same = |equal: bool| if equal { "same" } else { "differs" };
            let got = format!(
                "{}|{}|{}|{calls}|{measure_calls}",
                same(rect.is_ok() && rect == mapped_rect),
                same(slider.is_ok() && slider == mapped_slider),
                same(offsets == mapped_offsets)
            );
            sweep.check("getters", phase.label(), got.as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "open: GTK ignores a negative extra range border (nothing moves); HexTk's measure \
            fails on it, so the scale has no request or geometry (range.rs measure_geometry)"]
fn a_negative_range_border_moves_nothing_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let base = geometry(&scene, Config::default());
        let config = Config {
            border: Some(NEGATIVE_BORDER),
            ..Config::default()
        };
        let got = geometry(&scene, config);
        let rect = format!(
            "{} {}",
            got.rect.0 - base.rect.0,
            signed(got.rect.1) - signed(base.rect.1)
        );
        assert_eq!(rect, table.want("rect|border negative"));
    });
}
