use super::*;

#[test]
fn editor_width_change_only_reuses_width_independent_layout() {
    let view = TextView::new().unwrap();
    view.set_monospace(true).unwrap();
    view.set_wrap_mode(TextAttributeWrap::None).unwrap();
    view.set_viewport_only(true);
    view.get_buffer().set_text("some long source code here").unwrap();
    let wide = view.styled_layout(640.0).unwrap();
    assert!(Rc::ptr_eq(&wide, &view.styled_layout(80.0).unwrap()));
    // Force a fresh viewport through the paragraph cache at its new width.
    view.0.styled_layout.take();
    let narrow = view.styled_layout(80.0).unwrap();
    assert!(Rc::ptr_eq(&wide.row_tokens[0].1, &narrow.row_tokens[0].1));
    view.set_wrap_mode(TextAttributeWrap::WordCharacter).unwrap();
    let wrapped = view.styled_layout(640.0).unwrap();
    assert!(!Rc::ptr_eq(&wrapped, &view.styled_layout(80.0).unwrap()));
    view.set_wrap_mode(TextAttributeWrap::None).unwrap();
    view.set_justification(TextJustification::Center).unwrap();
    let centered = view.styled_layout(640.0).unwrap();
    assert!(!Rc::ptr_eq(&centered, &view.styled_layout(80.0).unwrap()));
}

#[test]
fn viewport_drag_reuses_wrapped_rows_and_recolors_utf8_glyphs() {
    let view = TextView::new().unwrap();
    view.set_viewport_only(true);
    view.set_wrap_mode(TextAttributeWrap::WordCharacter)
        .unwrap();
    let buffer = view.get_buffer();
    buffer
        .set_text("aébc\n\nwrapped text in the transcript with several words")
        .unwrap();
    let layout = view.styled_layout(96.0).unwrap();
    assert!(layout.lines.len() > 3);
    // The default headless theme can use the same foreground for both states.
    let mut services = view.derived_render_services().unwrap();
    services.selection_foreground = crate::color::GdkRgba::new(0.87, 0.13, 0.23, 1.0)
        .to_profiled(crate::color::RgbProfile::Srgb)
        .unwrap();
    for (end, anchor) in [(2, 1), (1, 2), (8, 1), (1, 8), (1, 1)] {
        buffer
            .select_range(
                buffer.iter_at_offset(end).unwrap(),
                buffer.iter_at_offset(anchor).unwrap(),
            )
            .unwrap();
        assert!(Rc::ptr_eq(&layout, &view.styled_layout(96.0).unwrap()));
        let fills = layout.vector_fills(&view, &services).unwrap();
        let selected = fills
            .iter()
            .filter(|f| f.color == services.selection_background)
            .count();
        let range = buffer.selection_bounds();
        let rows = layout.display_line_index(range.end).unwrap()
            - layout.display_line_index(range.start).unwrap();
        assert_eq!(selected, if end == anchor { 0 } else { rows + 1 });
        assert_eq!(
            fills
                .iter()
                .any(|f| f.color == services.selection_foreground),
            end != anchor
        );
    }
    buffer.set_text("changed").unwrap();
    assert!(!Rc::ptr_eq(&layout, &view.styled_layout(96.0).unwrap()));
}

#[test]
fn wide_gpu_selection_and_caret_after_buffer_restore_use_solid_rects() {
    use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
    use crate::geometry::PixelDimensions;
    use crate::gpu::{GpuDrawList, GpuDrawOp};
    use crate::scaling::ScaleFactor;
    use crate::surface::{CpuSurface, RgbaPixel};
    use crate::widget::WidgetDrawContext;

    let view = TextView::new().unwrap();
    view.set_viewport_only(true);
    view.get_buffer().set_text("replacement").unwrap();
    let buffer = TextBuffer::new();
    buffer.set_text("MAX_CHUNK = 24_000\n\n# Wiki constants\nINVALID_PAGE = 1").unwrap();
    view.set_buffer(Some(buffer.clone())).unwrap();
    let mut services = view.derived_render_services().unwrap();
    let blue = RgbaPixel::new(191, 214, 251, 255);
    services.selection_background = crate::color::ProfiledColor::from_pixel(
        blue, crate::color::RgbProfile::Srgb,
    );
    view.set_render_services(Some(Rc::new(services))).unwrap();

    let bounds = PixelDimensions::new(1300, 120).unwrap().bounds();
    let phys = PixelDimensions::new(2600, 240).unwrap();
    let target = Rc::new(RefCell::new(CpuSurface::new(phys, RgbaPixel::TRANSPARENT).unwrap()));
    let list = Rc::new(RefCell::new(GpuDrawList::new(2600, 240, phys.bounds())));
    let ctx = WidgetDrawContext::new(target, bounds)
        .with_scale(ScaleFactor::new(2, 1).unwrap()).unwrap()
        .with_direct_surface(true).with_gpu_list(list.clone());
    for (end, anchor) in [(45, 2), (2, 45)] {
        buffer.select_range(buffer.iter_at_offset(end).unwrap(), buffer.iter_at_offset(anchor).unwrap()).unwrap();
        list.borrow_mut().ops.clear();
        assert!(view.draw_text_viewport(&ctx, bounds).unwrap());
        let ops = &list.borrow().ops;
        assert!(ops.iter().any(|op| matches!(op, GpuDrawOp::GlyphQuad { .. })));
        assert!(!ops.iter().any(|op| matches!(op, GpuDrawOp::ImageQuad { .. })));
        let bands = ops.iter().filter(|op| matches!(op, GpuDrawOp::FillRect { color, .. } if *color == blue)).count();
        assert_eq!(bands, 4);
    }

    let mut focus = GdkEvent::new(GdkEventType::FocusChange);
    focus.set_payload(GdkEventPayload::Focus { in_: true }).unwrap();
    view.widget().send_focus_change(&focus, true);
    buffer.place_cursor(buffer.iter_at_offset(1).unwrap()).unwrap();
    list.borrow_mut().ops.clear();
    assert!(view.draw_text_viewport(&ctx, bounds).unwrap());
    let ops = &list.borrow().ops;
    assert!(!ops.iter().any(|op| matches!(op, GpuDrawOp::ImageQuad { .. })));
    assert!(ops.iter().any(|op| matches!(op,
        GpuDrawOp::FillRect { rect, .. } if rect.width() == 2 && rect.height() > 2
    )));
}

#[test]
fn horizontal_scroll_only_damages_occupied_rows() {
    let view = TextView::new().unwrap();
    view.set_wrap_mode(TextAttributeWrap::None).unwrap();
    view.set_viewport_only(true);
    view.get_buffer().set_text(&"abc".repeat(200)).unwrap();
    let layout = view.layout_rows(480.0, 0, 400, None).unwrap();
    let rows = view.frame_rows(&layout, 0, 400).unwrap();
    let (start, end) = rows[0].band(0, 400).unwrap();
    assert!(end < 400);
    assert_eq!(changed_bands(&rows, &rows, (0, 0), (18, 0), 400), [(start, end - start)]);
    assert!(changed_bands(&rows, &rows, (18, 0), (18, 0), 400).is_empty());
}

#[test]
fn editing_one_line_keeps_the_rows_above_and_below() {
    let view = TextView::new().unwrap();
    view.set_monospace(true).unwrap();
    view.set_wrap_mode(TextAttributeWrap::None).unwrap();
    view.set_viewport_only(true);
    let buffer = view.get_buffer();
    buffer.set_text("first\nsecond\nthird").unwrap();
    let rows = || {
        let layout = view.layout_rows(480.0, 0, 400, None).unwrap();
        view.frame_rows(&layout, 0, 400).unwrap()
    };
    let initial = rows();
    let at = buffer.iter_at_line_offset(1, 3);
    let end = buffer.replace(at, at, "é").unwrap();
    let edited = rows();
    let (start, bottom) = initial[1].band(0, 400).unwrap();
    let expected = [(start, bottom - start)];
    assert_eq!(changed_bands(&initial, &edited, (0, 0), (0, 0), 400), expected);
    buffer.replace(buffer.iter_at_line_offset(1, 3), end, "").unwrap();
    assert_eq!(changed_bands(&edited, &rows(), (0, 0), (0, 0), 400), expected);
}

#[test]
fn reflow_and_deletion_cover_both_old_and_new_rows() {
    let view = TextView::new().unwrap();
    view.set_viewport_only(true);
    view.set_wrap_mode(TextAttributeWrap::WordCharacter).unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("first\nmid\nlast").unwrap();
    let rows = || {
        let layout = view.layout_rows(100.0, 0, 500, None).unwrap();
        view.frame_rows(&layout, 0, 500).unwrap()
    };
    let initial = rows();
    let at = buffer.iter_at_line(1);
    buffer.replace(at, at, "more words to force a second line ").unwrap();
    let wrapped = rows();
    assert!(wrapped[2].end > initial[2].end);
    let start = initial[1].band(0, 500).unwrap().0;
    let bottom = wrapped[2].band(0, 500).unwrap().1;
    let expected = [(start, bottom - start)];
    assert_eq!(changed_bands(&initial, &wrapped, (0, 0), (0, 0), 500), expected);
    buffer.replace(buffer.iter_at_line(1), buffer.iter_at_line(2), "").unwrap();
    assert_eq!(changed_bands(&wrapped, &rows(), (0, 0), (0, 0), 500), expected);
}

#[test]
fn insertion_caret_has_solid_pixel_edges_at_each_position() {
    use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};

    let view = TextView::new().unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("def is_wiki(link):\n\n").unwrap();
    let mut focus = GdkEvent::new(GdkEventType::FocusChange);
    focus.set_payload(GdkEventPayload::Focus { in_: true }).unwrap();
    view.widget().send_focus_change(&focus, true);
    let services = view.derived_render_services().unwrap();

    for offset in 0..=buffer.end_iter().offset() {
        let pos = buffer.iter_at_offset(offset as i64).unwrap();
        buffer.place_cursor(pos).unwrap();
        let layout = view.styled_layout(480.0).unwrap();
        let x = layout.cursor_locations(pos).unwrap()[0][0];
        let fills = layout.vector_fills(&view, &services).unwrap();
        let stem = fills.last().unwrap().path.bounds().unwrap();
        assert_eq!(stem.minimum().x(), x.round());
        assert!(stem.maximum().x() >= stem.minimum().x() + 1.0);
    }
}

#[test]
fn markdown_is_view_local_and_uses_css_and_source_offsets() {
    let text = "# Café **bold**\n*étude* [site](https://example.org)\n#### plain\nFinal";
    let buffer = TextBuffer::from_text(text).unwrap();
    let plain = TextView::new_with_buffer(buffer.clone()).unwrap();
    let view = TextView::new_with_buffer(buffer.clone()).unwrap();
    let context = view.widget().get_style_context().unwrap();
    context.add_class("notes").unwrap();
    let css = crate::css::CssProvider::new();
    css.load_from_data("textview.notes heading.h1 { font-size: 24px; color: #123456; }
        textview.notes strong { font-weight: 600; }", 800).unwrap();
    context.add_css_provider(&css, 800);
    let opts = MarkdownOptions::none().headings(1..=3).bold(true).italic(true)
        .links(LinkMode::DisplayOnly).markers(MarkerMode::Hidden);
    view.set_markdown_options(opts).unwrap();
    let layout = view.styled_layout(480.).unwrap();
    let at = |n| layout.spans.iter().find(|s| s.source.start <= n && n < s.source.end).map(|s| &s.values);
    assert!(at(0).is_none() && at(7).is_none());
    assert_eq!(at(2).unwrap().font.as_ref().unwrap().size, 24 * crate::text_attributes::TEXT_FONT_SCALE);
    assert!(at(2).unwrap().foreground.is_some());
    assert_eq!(at(9).unwrap().font.as_ref().unwrap().weight, 600);
    assert_eq!(at(17).unwrap().font.as_ref().unwrap().style, crate::text_attributes::TextFontStyle::Italic);
    assert_eq!(at(25).unwrap().underline, crate::text_attributes::TextUnderline::Single);
    assert!(at(33).is_none());
    assert!(at(text.chars().count() - 14).is_some());
    assert_eq!(plain.styled_layout(480.).unwrap().spans[0].source.start, 0);
    view.set_markdown_options(opts).unwrap();
    assert!(Rc::ptr_eq(&layout, &view.styled_layout(480.).unwrap()));
    css.load_from_data("textview.notes heading.h1 { font-size: 32px; }", 800).unwrap();
    let changed = view.styled_layout(480.).unwrap();
    assert!(changed.lines[0].height > layout.lines[0].height);
    view.set_markdown(false).unwrap();
    assert_eq!(view.styled_layout(480.).unwrap().spans[0].source.start, 0);
    assert_eq!(buffer.text(), text);
}

#[test]
fn markdown_reveals_active_line_and_aligns_table_cells() {
    let view = TextView::new().unwrap();
    let buffer = view.get_buffer();
    buffer.set_text("**one**\n*two*\n| Name | Value |\n| --- | --- |\n| 水 | 42 |\n").unwrap();
    buffer.place_cursor(buffer.iter_at_offset(1).unwrap()).unwrap();
    let css = crate::css::CssProvider::new();
    css.load_from_data("textview table th { background-color: #dae5f6; }
        textview table td { padding: 4px 8px; }", 800).unwrap();
    view.widget().get_style_context().unwrap().add_css_provider(&css, 800);
    view.set_markdown(true).unwrap();
    let layout = view.styled_layout(320.).unwrap();
    assert_eq!(layout.spans[0].source.start, 0);
    assert!(layout.lines[2].background.is_some());
    assert_eq!(layout.lines[4].margin_left, layout.lines[0].margin_left + 8.);
    assert_eq!(layout.tab_spans.len(), 2);
    let column = |row| layout.clusters.iter().find(|c| c.line == row && c.x > 150.).unwrap().x;
    assert_eq!(column(2), column(4));
    buffer.place_cursor(buffer.iter_at_line(1)).unwrap();
    let edited = view.styled_layout(320.).unwrap();
    assert_eq!(edited.spans[0].source.start, 2);
    assert!(edited.spans.iter().any(|s| s.source.start == 8));
    view.set_markdown_options(MarkdownOptions::none().bold(true).markers(MarkerMode::Hidden)).unwrap();
    let limited = view.styled_layout(320.).unwrap();
    assert!(limited.tab_spans.is_empty());
    assert!(limited.spans.iter().any(|s| s.source.start == 8));
}
