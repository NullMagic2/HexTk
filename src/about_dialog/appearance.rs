//! Presentation only. StackSwitcher owns page selection, focus and activation.
use super::*;
use crate::frame::blend_rgba;
use crate::geometry::PixelRect;
use crate::radio_button::RadioButton;
use crate::surface::RgbaPixel as Color;
use crate::widget::{WidgetDraw, WidgetStateFlags};

fn bounds(w: &WidgetState) -> Result<PixelRect, ToolkitError> {
    let a = w.allocation();
    Ok(PixelRect::new(a.x.into(), a.y.into(), a.width.max(0) as u32, a.height.max(0) as u32)?)
}

fn paper(theme: &crate::theme::Theme) -> (Color, Color, Color) {
    let p = theme.palette;
    let dark = theme.variant.is_dark();
    let base = p.surfaces.card.0;
    let top = if dark { blend_rgba(base, Color::WHITE, 0.105) } else { p.surfaces.window.0 };
    let bottom = if dark { blend_rgba(base, Color::WHITE, 0.04) } else { p.surfaces.elevated.0 };
    (top, bottom, blend_rgba(p.borders.default.0, p.borders.strong.0, 0.55))
}

pub(super) fn install_card(root: &WidgetBox, stack: &Stack, nav: &StackSwitcher) -> Result<(), ToolkitError> {
    let (stack, nav) = (stack.downgrade(), nav.downgrade());
    root.widget().connect_draw(move |e| {
        if let (Some(s), Some(n)) = (stack.upgrade(), nav.upgrade()) {
            let _ = draw_card(e, &s, &n);
        }
        false
    })?;
    Ok(())
}

fn draw_card(e: &WidgetDraw, s: &Stack, nav: &StackSwitcher) -> Result<(), ToolkitError> {
    let ctx = &e.context;
    let rect = bounds(&s.widget())?;
    let theme = crate::theme::current_theme();
    let (top, bottom, border) = paper(&theme);
    let fx = crate::effects::current_effect_settings();
    let r: f64 = if fx.effective_corners().enabled { 10. } else { 0. };
    if fx.effective_shadows().needs_shadow_pass() && rect.width() > 4 && ctx.clip.bottom() > rect.bottom() - 8 {
        let shadow = PixelRect::new(rect.x() + 2, rect.bottom() - 8, rect.width() - 4, 16)?;
        let alpha = if theme.variant.is_dark() { 78 } else { 32 };
        ctx.fill_rounded_vertical_gradient(
            shadow,
            [r; 4],
            Color::new(0, 0, 0, alpha),
            Color::new(0, 0, 0, alpha / 3),
            Color::TRANSPARENT,
            rect.bottom() as f64,
            shadow.bottom() as f64,
            0.45,
        )?;
    }
    if ctx.clip.intersection(rect).is_some() {
        if fx.effective_gradients().needs_gradient_pass() {
            ctx.fill_rounded_vertical_gradient(
                rect,
                [r; 4],
                top,
                blend_rgba(top, bottom, 0.5),
                bottom,
                rect.y() as f64,
                rect.bottom() as f64,
                0.5,
            )?;
            ctx.fill_rounded_box_radii(rect, [r; 4], Color::TRANSPARENT, 1., border)?;
        } else {
            ctx.fill_rounded_box_radii(rect, [r; 4], top, 1., border)?;
        }
    }
    let strip = nav.widget();
    if strip.is_visible() && ctx.clip.y() <= rect.y() {
        // Paint in strip coordinates so the sloped edges can overlap. The
        // buttons keep their own focus, input, and label allocations.
        let rtl = strip.direction() == crate::widget_layout::WidgetLayoutDirection::RightToLeft;
        let side = crate::NotebookTabPosition::Top;
        let buttons = nav.visible_buttons();
        let tabs = buttons.iter().enumerate();
        for (i, b) in tabs.clone().rev().filter(|(_, b)| !b.is_active()).chain(tabs.filter(|(_, b)| b.is_active())) {
            let w = b.widget();
            let slot = crate::notebook::tab::overlap(bounds(&w)?, side, rtl, i + 1 == buttons.len())?;
            let hover = w.get_state_flags().contains(WidgetStateFlags::PRELIGHT);
            crate::notebook::tab::paint(ctx, slot, side, rtl, r.min(9.), b.is_active(), hover, top, border)?;
        }
    }
    Ok(())
}

pub(super) fn tab(sw: &StackSwitcher, b: &RadioButton) -> Result<(), ToolkitError> {
    // State changes already repaint the button. Include just the sloped
    // edge that extends into its neighbour when selection changes.
    let (nav, button) = (sw.downgrade(), b.downgrade());
    b.connect_toggled(move |_| {
        if let (Some(nav), Some(b)) = (nav.upgrade(), button.upgrade()) {
            let strip = nav.widget();
            let a = b.widget().allocation();
            let x = a.x - strip.allocation().x;
            let n = crate::notebook::tab::OVERLAP as i32;
            let edge = if strip.direction() == crate::widget_layout::WidgetLayoutDirection::RightToLeft { x - n } else { x + a.width };
            let _ = strip.queue_draw_area(edge, 0, n, a.height);
        }
    })?;
    setup(sw, b, true)
}
pub(super) fn segment(sw: &StackSwitcher, b: &RadioButton) -> Result<(), ToolkitError> {
    setup(sw, b, false)
}

fn setup(sw: &StackSwitcher, btn: &RadioButton, tabs: bool) -> Result<(), ToolkitError> {
    btn.widget().set_size_request(if tabs { 90 } else { 86 }, 32);
    let (nav, button) = (sw.downgrade(), btn.downgrade());
    btn.widget().connect_draw(move |e| {
        let (Some(nav), Some(b)) = (nav.upgrade(), button.upgrade()) else {
            return false;
        };
        draw_control(e, &nav, &b, tabs).is_ok()
    })?;
    Ok(())
}

fn draw_control(e: &WidgetDraw, nav: &StackSwitcher, b: &RadioButton, tabs: bool) -> Result<(), ToolkitError> {
    let rect = bounds(&e.widget)?;
    let ctx = &e.context;
    let theme = crate::theme::current_theme();
    if !tabs {
        let active = b.is_active();
        let hover = e.widget.get_state_flags().contains(WidgetStateFlags::PRELIGHT);
        let round = crate::effects::current_effect_settings().effective_corners().enabled;
        let strip = bounds(&nav.widget())?;
        let l = if round && rect.x() == strip.x() { 7. } else { 0. };
        let r = if round && rect.right() == strip.right() { 7. } else { 0. };
        let p = theme.palette;
        let accent = theme.resolved_accent;
        let fill = if active {
            accent.soft.0
        } else if hover {
            accent.soft_hover.0
        } else {
            p.surfaces.elevated.0
        };
        let edge = if active { accent.base.0 } else { p.borders.default.0 };
        ctx.fill_rounded_box_radii(rect, [l, r, r, l], fill, 1., edge)?;
    }
    if e.widget.has_visible_focus()? && rect.width() > 16 && rect.height() > 10 {
        let focus = PixelRect::new(rect.x() + 8, rect.y() + 5, rect.width() - 16, rect.height() - 10)?;
        ctx.fill_rounded_box(focus, 3., Color::TRANSPARENT, 1, theme.palette.borders.focus_ring.0)?;
    }
    if let Some(child) = b.button().get_child() {
        child.widget_state().draw_checked(ctx)?;
    }
    Ok(())
}
