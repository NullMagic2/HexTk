//! Module: hex_toolkit.tests.verify_gtk.k06.vfuncs
//! Purpose: Drive the GtkCellRenderer virtual methods through the public calls with two
//! subclasses, against GTK 3.24: a legacy class with only get_size (30x12) and a
//! width-for-height class with the four preferred-size methods; both log activate,
//! start_editing and render with their arguments in every mode.
//! Created: 2026-11-23
//! Architecture: probes/vfuncs.out (V/probes/gtk-k06/vfuncs.c); each row is the public call's
//! result then the virtual methods it invoked, in order. HexTk's twins implement
//! CellRendererClass; sizes are measured against a mapped tree view host.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{
    CellActivation, CellDimensions, CellEditable, CellPaint, CellRenderContext, CellRenderer,
    CellRendererClass, CellRendererError, CellRendererFlags, CellRendererMode, CellRequestMode,
    CellRequisition, CellValue,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/vfuncs.out");
const KEY_FIELDS: usize = 2;

type Log = Rc<RefCell<Vec<String>>>;

fn rect(rect: PixelRect) -> String {
    format!(
        "{},{},{},{}",
        rect.x(),
        rect.y(),
        rect.width(),
        rect.height()
    )
}

fn log_render(log: &Log, activation: &CellActivation) {
    log.borrow_mut().push(format!(
        "render:{}:{}:{:#x}",
        rect(activation.background_area),
        rect(activation.cell_area),
        activation.flags.bits()
    ));
}

struct Legacy(Log);

impl CellRendererClass for Legacy {
    fn get_size(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
    ) -> Result<CellDimensions, CellRendererError> {
        self.0.borrow_mut().push("get_size:null".to_owned());
        Ok(CellDimensions {
            width: 30,
            height: 12,
        })
    }

    fn render(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
        activation: &CellActivation,
    ) -> Result<CellPaint, CellRendererError> {
        log_render(&self.0, activation);
        Ok(CellPaint::default())
    }

    fn activate(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
        a: &CellActivation,
    ) -> Result<bool, CellRendererError> {
        self.0.borrow_mut().push(format!(
            "activate:{}:{}:{}:{:#x}",
            a.path,
            rect(a.background_area),
            rect(a.cell_area),
            a.flags.bits()
        ));
        Ok(true)
    }

    fn start_editing(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
        a: &CellActivation,
    ) -> Result<Option<CellEditable>, CellRendererError> {
        let line = format!("start_editing:{}:{:#x}", a.path, a.flags.bits());
        self.0.borrow_mut().push(line);
        Ok(None)
    }
}

struct Modern(Log);

impl Modern {
    fn note(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }
}

impl CellRendererClass for Modern {
    fn get_request_mode(&self, _renderer: &CellRenderer) -> CellRequestMode {
        self.note("get_request_mode".to_owned());
        CellRequestMode::WidthForHeight
    }

    fn get_preferred_width(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
    ) -> Result<CellRequisition, CellRendererError> {
        self.note("get_preferred_width".to_owned());
        Ok(CellRequisition {
            minimum: 20,
            natural: 40,
        })
    }

    fn get_preferred_height(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
    ) -> Result<CellRequisition, CellRendererError> {
        self.note("get_preferred_height".to_owned());
        Ok(CellRequisition {
            minimum: 10,
            natural: 14,
        })
    }

    fn get_preferred_width_for_height(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
        height: u32,
    ) -> Result<CellRequisition, CellRendererError> {
        self.note(format!("get_preferred_width_for_height:{height}"));
        Ok(CellRequisition {
            minimum: height + 5,
            natural: height + 9,
        })
    }

    fn get_preferred_height_for_width(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
        width: u32,
    ) -> Result<CellRequisition, CellRendererError> {
        self.note(format!("get_preferred_height_for_width:{width}"));
        Ok(CellRequisition {
            minimum: 11,
            natural: 15,
        })
    }

    fn render(
        &self,
        _renderer: &CellRenderer,
        _context: &CellRenderContext,
        activation: &CellActivation,
    ) -> Result<CellPaint, CellRendererError> {
        log_render(&self.0, activation);
        Ok(CellPaint::default())
    }
}

fn pair(value: Result<CellRequisition, CellRendererError>) -> String {
    value.map_or("error".to_owned(), |r| {
        format!("{},{}", r.minimum, r.natural)
    })
}

fn rows(renderer: &CellRenderer, log: &Log, host: &CellRenderContext) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    let mut row = |step: &str, value: String| {
        let calls = std::mem::take(&mut *log.borrow_mut()).join(",");
        rows.push((step.to_owned(), format!("{value}|[{calls}]")));
    };
    let mode = match renderer.get_request_mode() {
        CellRequestMode::HeightForWidth => 0,
        CellRequestMode::WidthForHeight => 1,
        CellRequestMode::ConstantSize => 2,
    };
    row("get_request_mode", mode.to_string());
    row(
        "get_preferred_width",
        pair(renderer.get_preferred_width(host)),
    );
    row(
        "get_preferred_height",
        pair(renderer.get_preferred_height(host)),
    );
    let value = pair(renderer.get_preferred_height_for_width(host, 50));
    row("get_preferred_height_for_width", value);
    let value = pair(renderer.get_preferred_width_for_height(host, 20));
    row("get_preferred_width_for_height", value);
    let value = renderer
        .get_preferred_size(host)
        .map_or("error".to_owned(), |s| {
            format!(
                "{}x{},{}x{}",
                s.minimum.width, s.minimum.height, s.natural.width, s.natural.height
            )
        });
    row("get_preferred_size", value);
    let area = PixelRect::new(0, 0, 100, 30).unwrap();
    let value = renderer
        .get_size(host, Some(area))
        .map_or("error".to_owned(), |s| {
            format!("{},{},{},{}", s.x_offset, s.y_offset, s.width, s.height)
        });
    row("get_size", value);
    let value = renderer
        .get_aligned_area(host, CellRendererFlags::default(), area)
        .map_or("error".to_owned(), rect);
    row("get_aligned_area", value);
    renderer.set_fixed_size(25, -1).unwrap();
    row(
        "get_preferred_width fixed",
        pair(renderer.get_preferred_width(host)),
    );
    row(
        "get_preferred_height fixed",
        pair(renderer.get_preferred_height(host)),
    );
    renderer.set_fixed_size(-1, -1).unwrap();
    let background = PixelRect::new(2, 3, 110, 34).unwrap();
    let cell = PixelRect::new(4, 5, 100, 30).unwrap();
    let _ = renderer.render(host, background, cell, CellRendererFlags::SELECTED);
    row("render", "done".to_owned());
    renderer.set_visible(false).unwrap();
    let _ = renderer.render(host, background, cell, CellRendererFlags::default());
    row("render hidden", "done".to_owned());
    renderer.set_visible(true).unwrap();
    for (name, mode) in [
        ("inert", CellRendererMode::Inert),
        ("activatable", CellRendererMode::Activatable),
        ("editable", CellRendererMode::Editable),
    ] {
        renderer
            .set_property("mode", CellValue::Mode(mode))
            .unwrap();
        let activation = |path: &str, flags| CellActivation {
            event: None,
            path: path.to_owned(),
            background_area: background,
            cell_area: cell,
            flags,
        };
        let ok = renderer
            .activate(host, &activation("3", CellRendererFlags::PRELIT))
            .unwrap_or(false);
        row(&format!("activate {name}"), u8::from(ok).to_string());
        let editor = renderer
            .start_editing(host, &activation("4", CellRendererFlags::FOCUSED))
            .ok()
            .flatten();
        let shown = if editor.is_some() { "editable" } else { "null" };
        row(&format!("start_editing {name}"), shown.to_owned());
    }
    rows
}

fn sweep(title: &'static str, class: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let view = TreeView::new().unwrap();
        let widget = view.widget();
        let _host = scene.place(&OwnedWidget::new(view), Phase::Mapped);
        let host = CellRenderContext::for_widget(&widget).unwrap();
        let log: Log = Rc::default();
        let renderer = if class == "legacy" {
            CellRenderer::new(Rc::new(Legacy(log.clone())))
        } else {
            CellRenderer::new(Rc::new(Modern(log.clone())))
        };
        let mut sweep = Sweep::new(title);
        for (step, got) in rows(&renderer, &log, &host) {
            sweep.check(
                &step,
                class,
                got.as_str(),
                table.want(&format!("{class}|{step}")),
            );
        }
        sweep.finish();
    });
}

#[test]
fn legacy_get_size_renderer_vfuncs_run_from_the_public_calls_like_gtk() {
    sweep("legacy renderer vfuncs", "legacy");
}

#[test]
fn width_for_height_renderer_vfuncs_run_from_the_public_calls_like_gtk() {
    sweep("width-for-height renderer vfuncs", "modern");
}
