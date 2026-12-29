//! Integration tests for HexTk Classic Notebook base class.

#![deny(unsafe_code)]

use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::gpu::{GpuDrawList, GpuDrawOp};
use hex_toolkit::{Notebook, NotebookTabPosition};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::theme::{StyleEngine, Theme, set_theme};
use hex_toolkit::widget::{Label, WidgetDrawContext};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::RefCell;
use std::rc::Rc;

fn bind_tree(obj: &OwnedWidget, screen: &GdkScreen, env: &hex_toolkit::style_context::StyleEnvironment) {
    if let Ok(ctx) = obj.widget_state().get_style_context() {
        ctx.set_screen(Some(screen), Some(env));
    }
    if let Ok(children) = obj.all_children() {
        for c in children {
            bind_tree(&c, screen, env);
        }
    }
}

fn build_notebook(theme: Theme, pos: NotebookTabPosition, rtl: bool) -> (Window, Notebook, StyleEngine) {
    set_theme(theme.clone());
    set_effect_settings(EffectSettings::full());
    let win = Window::new();
    win.install_base_header_bar(Some("Preferences"), true).unwrap();
    let nb = Notebook::new();
    nb.set_tab_position(pos).unwrap();
    for name in ["General", "Profile", "Display", "Advanced"] {
        nb.append_page(&OwnedWidget::new(Label::new(format!("{name} content"))), &OwnedWidget::new(Label::new(name))).unwrap();
    }
    nb.set_current_page(1).unwrap();
    win.set_child(Some(&OwnedWidget::new(nb.clone()))).unwrap();

    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(theme);
    let _b = engine.bind_screen(&env, &screen);
    bind_tree(&OwnedWidget::new(win.clone()), &screen, &env);
    if rtl {
        nb.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
    }
    win.widget().show_all().unwrap();
    nb.set_current_page(1).unwrap();
    win.widget().size_allocate(GdkRectangle { x: 0, y: 0, width: 600, height: 420 }).unwrap();
    (win, nb, engine)
}

#[test]
fn notebook_renders_seamless_selected_tab_across_positions_themes_and_scales() {
    for theme in [Theme::light(), Theme::dark()] {
        for pos in [
            NotebookTabPosition::Top,
            NotebookTabPosition::Bottom,
            NotebookTabPosition::Left,
            NotebookTabPosition::Right,
        ] {
            let (win, nb, _eng) = build_notebook(theme.clone(), pos, false);
            for (n, d) in [(1, 1), (5, 4), (3, 2), (2, 1)] {
                let scale = ScaleFactor::new(n, d).unwrap();
                let surf = win.render_offscreen_surface(600, 420, scale).unwrap();
                assert!(surf.pixels().iter().any(|p| p.alpha > 0), "empty surface for {pos:?} scale {n}/{d}");
            }
            assert_eq!(nb.current_page(), 1);
        }
    }
}

#[test]
fn notebook_uses_gpu_rounded_boxes_and_skips_page_when_only_header_clipped() {
    let (_win, nb, _eng) = build_notebook(Theme::light(), NotebookTabPosition::Top, false);
    let dims = PixelDimensions::new(600, 420).unwrap();
    let target = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    let full_list = Rc::new(RefCell::new(GpuDrawList::new(600, 420, dims.bounds())));
    let full_ctx = WidgetDrawContext::new(target.clone(), dims.bounds())
        .with_direct_surface(true)
        .with_gpu_list(full_list.clone());
    nb.widget().set_mapped(true).unwrap();
    nb.widget().draw_checked(&full_ctx).unwrap();
    let full_ops = full_list.borrow().ops.clone();
    assert!(
        full_ops.iter().any(|op| matches!(op, GpuDrawOp::RoundedBox { .. } | GpuDrawOp::RoundedVerticalGradient { .. })),
        "Notebook must emit GPU SDF ops for tabs and page"
    );

    // Clipping strictly to the top 30px tab strip must NOT emit a full-page 600x380 RoundedBox.
    let hdr_clip = PixelRect::new(0, 0, 600, 30).unwrap();
    let hdr_list = Rc::new(RefCell::new(GpuDrawList::new(600, 420, hdr_clip)));
    let hdr_ctx = WidgetDrawContext::new(target, hdr_clip)
        .with_direct_surface(true)
        .with_gpu_list(hdr_list.clone());
    nb.widget().draw_checked(&hdr_ctx).unwrap();
    let has_tall_page_op = hdr_list.borrow().ops.iter().any(|op| match op {
        GpuDrawOp::RoundedBox { rect, .. } | GpuDrawOp::ImageQuad { rect, .. } => rect.height() > 100,
        _ => false,
    });
    assert!(!has_tall_page_op, "header-only clip must skip repainting the page body");
}

#[test]
fn notebook_supports_show_tabs_show_border_and_rtl() {
    let (win, nb, _eng) = build_notebook(Theme::light(), NotebookTabPosition::Top, true);
    let s1 = ScaleFactor::new(1, 1).unwrap();
    let _ = win.render_offscreen_surface(600, 420, s1).unwrap();
    nb.set_show_border(false).unwrap();
    let _ = win.render_offscreen_surface(600, 420, s1).unwrap();
    nb.set_show_tabs(false).unwrap();
    let _ = win.render_offscreen_surface(600, 420, s1).unwrap();
    nb.set_show_tabs(true).unwrap();
    nb.set_show_border(true).unwrap();
    nb.set_current_page(0).unwrap();
    let _ = win.render_offscreen_surface(600, 420, s1).unwrap();
}

#[test]
fn notebook_tabs_fit_names_without_clipping_and_ellipsize_long_titles() {
    set_theme(Theme::light());
    set_effect_settings(EffectSettings::full());
    let win = Window::new();
    let nb = Notebook::new();
    let short_lbl = Label::new("General");
    let med_lbl = Label::new("Syntax highlighting");
    let long_lbl = Label::new("Very long configuration page title that must trail cleanly when constrained");
    let p0 = nb.append_page(&OwnedWidget::new(Label::new("a")), &OwnedWidget::new(short_lbl.clone())).unwrap();
    let p1 = nb.append_page(&OwnedWidget::new(Label::new("b")), &OwnedWidget::new(med_lbl.clone())).unwrap();
    let p2 = nb.append_page(&OwnedWidget::new(Label::new("c")), &OwnedWidget::new(long_lbl.clone())).unwrap();
    let _ = (p0, p2);
    assert_eq!(short_lbl.ellipsize(), hex_toolkit::text_layout::TextEllipsizeMode::End);
    assert_eq!(med_lbl.ellipsize(), hex_toolkit::text_layout::TextEllipsizeMode::End);
    assert_eq!(long_lbl.ellipsize(), hex_toolkit::text_layout::TextEllipsizeMode::End);

    win.set_child(Some(&OwnedWidget::new(nb.clone()))).unwrap();
    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let env = win.environment().style_environment();
    let engine = StyleEngine::new(Theme::light());
    let _b = engine.bind_screen(&env, &screen);
    bind_tree(&OwnedWidget::new(win.clone()), &screen, &env);
    win.widget().show_all().unwrap();
    nb.set_current(p1).unwrap();

    // Constrained width (360px): every tab must stay inside the header, short/medium tabs keep space,
    // and the overly long tab shrinks cleanly and trails with an ellipsis.
    win.widget().size_allocate(GdkRectangle { x: 0, y: 0, width: 360, height: 260 }).unwrap();
    let nb_alloc = nb.widget().allocation();
    let s_alloc = short_lbl.widget().allocation();
    let m_alloc = med_lbl.widget().allocation();
    let l_alloc = long_lbl.widget().allocation();
    assert!(s_alloc.width >= 40, "short tab label too narrow: {s_alloc:?}");
    assert!(m_alloc.width >= 48, "medium tab label too narrow: {m_alloc:?}");
    assert!(l_alloc.width >= 48, "long tab label must still have room to start displaying name: {l_alloc:?}");
    assert!(
        l_alloc.x + l_alloc.width <= nb_alloc.x + nb_alloc.width,
        "long tab label overflowed notebook header: {l_alloc:?} vs {nb_alloc:?}"
    );
    let _ = win.render_offscreen_surface(360, 260, ScaleFactor::new(2, 1).unwrap()).unwrap();
}
