//! Module: hex_toolkit.tests.verify_hex.h06b.headerbars
//! Purpose: Prove HeaderBar builtin title Labels, forall order, provider measurement and
//! allocation, and decoration-layout grammar, qualification and defaults, through custom
//! title replacement, hidden children and destroy.
//! Created: 2026-11-24
//! Architecture: Real HeaderBars admit real buttons; layout captures query a scripted provider
//! that answers per measure target, so each request and rectangle follows from fixed sizes.

use hex_toolkit::header_bar::{
    HEADER_BAR_MIN_TITLE_CHARACTERS, HeaderBar, HeaderBarDecorationContext,
    HeaderBarDecorationKind, HeaderBarDecorationLayoutSource, HeaderBarDecorationSide,
    HeaderBarExpand, HeaderBarMeasureTarget, HeaderBarPack,
};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;

fn shown_button() -> (Button, OwnedWidget) {
    let button = Button::new("b");
    button.widget().set_visible(true).unwrap();
    let object = OwnedWidget::new(button.clone());
    (button, object)
}

fn labels(object: &OwnedWidget) -> Vec<Label> {
    object
        .children()
        .unwrap()
        .iter()
        .map(|child| {
            child
                .downcast_ref::<Label>()
                .expect("builtin label")
                .clone()
        })
        .collect()
}

#[test]
fn builtin_titles_use_no_wrap_end_ellipsis_labels_with_five_character_titles() {
    let bar = HeaderBar::new().unwrap();
    bar.set_title(Some("Title")).unwrap();
    let snapshot = bar.snapshot();
    let builtin = snapshot
        .builtin_title
        .as_ref()
        .expect("builtin title bundle");
    for (name, object) in [
        ("display", &builtin.display.object),
        ("sizing", &builtin.sizing),
    ] {
        let pair = labels(object);
        assert_eq!(pair.len(), 2, "{name}: title and subtitle");
        for label in &pair {
            assert!(!label.line_wrap() && label.single_line_mode(), "{name}");
            assert_eq!(label.ellipsize(), TextEllipsizeMode::End, "{name}");
        }
        assert_eq!(
            pair[0].width_chars(),
            HEADER_BAR_MIN_TITLE_CHARACTERS as i32,
            "{name}"
        );
        assert_eq!(
            pair[1].width_chars(),
            -1,
            "{name}: subtitles have no width hint"
        );
        // GTK's init_sizing_box labels are created with NULL text; only the display shows it.
        let text = if name == "display" { "Title" } else { "" };
        assert_eq!(pair[0].text(), text, "{name}");
    }
    let display = labels(&builtin.display.object);
    assert!(
        display[1].widget().no_show_all(),
        "the display subtitle excludes show_all"
    );
    assert!(!display[1].widget().is_visible(), "no subtitle yet");
    bar.set_subtitle(Some("Sub")).unwrap();
    assert!(display[1].widget().is_visible() && display[1].text() == "Sub");
    bar.set_subtitle(Some("")).unwrap();
    assert!(
        !display[1].widget().is_visible(),
        "empty text hides the line"
    );
    assert_eq!(
        bar.subtitle().as_deref(),
        Some(""),
        "but stays distinct from unset"
    );
    let custom = Label::new("custom");
    bar.set_custom_title(Some(&OwnedWidget::new(custom.clone())))
        .unwrap();
    assert!(
        bar.snapshot().builtin_title.is_none(),
        "a custom title replaces the bundle"
    );
    assert!(
        !builtin.display.object.widget_state().has_container_parent(),
        "the builtin display box is released from the bar"
    );
    bar.set_custom_title(None).unwrap();
    let rebuilt = bar.snapshot();
    let fresh = labels(
        &rebuilt
            .builtin_title
            .as_ref()
            .expect("rebuilt")
            .display
            .object,
    );
    assert_eq!(
        fresh[0].text(),
        "Title",
        "the nullable title survives replacement"
    );
    bar.widget().destroy();
    assert!(bar.set_title(Some("late")).is_err());
    assert_eq!(bar.title().as_deref(), Some("Title"));
}

#[test]
fn forall_and_measurement_follow_start_center_end_order_and_spacing() {
    let bar = HeaderBar::new().unwrap();
    bar.widget().set_visible(true).unwrap();
    let (_, first) = shown_button();
    let (_, second) = shown_button();
    let (_, last) = shown_button();
    let (hidden_button, hidden) = shown_button();
    hidden_button.widget().set_visible(false).unwrap();
    let first_id = bar.pack_start(&first).unwrap();
    let last_id = bar.pack_end(&last).unwrap();
    let second_id = bar.pack_start(&second).unwrap();
    let hidden_id = bar.pack_start(&hidden).unwrap();
    let all = OwnedWidget::new(bar.clone()).all_children().unwrap();
    let center = bar.snapshot().builtin_title.unwrap().display.object;
    let order: Vec<_> = [&first, &second, &hidden, &center, &last]
        .iter()
        .map(|object| {
            all.iter()
                .position(|child| child.shares_object_with(object))
        })
        .collect();
    assert_eq!(
        order,
        [Some(0), Some(1), Some(2), Some(3), Some(4)],
        "start children, the builtin display, then end children"
    );
    let capture = bar.capture_layout();
    let queries = std::cell::RefCell::new(Vec::new());
    let provider = |query: &hex_toolkit::header_bar::HeaderBarMeasureQuery| {
        queries
            .borrow_mut()
            .push((query.target, query.axis, query.for_size));
        let width = match query.target {
            HeaderBarMeasureTarget::Body => 20,
            HeaderBarMeasureTarget::BuiltinDisplay => 50,
            HeaderBarMeasureTarget::BuiltinSizing => 40,
        };
        let size = if query.axis == WidgetLayoutAxis::Horizontal {
            width
        } else {
            10
        };
        Ok(RequestedSize::new(size, size).unwrap())
    };
    let width = capture
        .measure(WidgetLayoutAxis::Horizontal, None, provider)
        .unwrap();
    assert_eq!(
        (width.minimum, width.natural),
        (3 * 20 + 50 + 4 * 6, 3 * 20 + 50 + 4 * 6),
        "three visible bodies, the display title and default spacing 6 after each"
    );
    assert!(
        queries
            .borrow()
            .iter()
            .any(|query| query.0 == HeaderBarMeasureTarget::BuiltinDisplay),
        "unconstrained widths measure the display bundle"
    );
    queries.borrow_mut().clear();
    let height = capture
        .measure(WidgetLayoutAxis::Vertical, None, provider)
        .unwrap();
    assert_eq!(
        (height.minimum, height.natural),
        (10, 10),
        "heights take the maximum"
    );
    assert!(
        queries
            .borrow()
            .iter()
            .any(|query| query.0 == HeaderBarMeasureTarget::BuiltinSizing),
        "heights measure the detached sizing bundle"
    );
    assert!(
        capture
            .measure(WidgetLayoutAxis::Vertical, Some(100), provider)
            .is_err(),
        "opposing-axis contextual measurement is unsupported"
    );
    let center_id = bar.snapshot().builtin_title.unwrap().display.id;
    let expansion: Vec<_> = [first_id, second_id, hidden_id, last_id, center_id]
        .into_iter()
        .map(|id| HeaderBarExpand {
            id,
            horizontal: false,
        })
        .collect();
    let geometry = capture
        .allocate(
            hex_toolkit::geometry::PixelRect::new(0, 0, 300, 10).unwrap(),
            &expansion,
            provider,
        )
        .unwrap();
    let rect = |id| {
        geometry
            .children
            .iter()
            .find(|child| child.id == id)
            .map(|child| child.rectangle)
    };
    assert_eq!(rect(first_id).map(|r| (r.x(), r.width())), Some((0, 20)));
    assert_eq!(rect(second_id).map(|r| r.x()), Some(26), "after spacing 6");
    assert_eq!(rect(last_id).map(|r| (r.x(), r.width())), Some((280, 20)));
    let title = geometry.center.expect("centered title");
    assert_eq!(
        (title.rectangle.x(), title.rectangle.width()),
        (125, 50),
        "the title is centered in the whole bar"
    );
    assert!(
        capture
            .allocate(
                hex_toolkit::geometry::PixelRect::new(0, 0, 300, 10).unwrap(),
                &expansion[..4],
                provider
            )
            .is_err(),
        "expansion must list every body"
    );
    bar.set_direction(WidgetLayoutDirection::RightToLeft);
    let mirrored = bar
        .capture_layout()
        .allocate(
            hex_toolkit::geometry::PixelRect::new(0, 0, 300, 10).unwrap(),
            &expansion,
            provider,
        )
        .unwrap();
    let start = mirrored
        .children
        .iter()
        .find(|child| child.id == first_id)
        .unwrap()
        .rectangle;
    assert_eq!(
        (start.x(), start.width()),
        (280, 20),
        "start children mirror to the right"
    );
    bar.widget().destroy();
    assert!(OwnedWidget::new(bar.clone()).all_children().is_err());
}

fn context() -> HeaderBarDecorationContext {
    HeaderBarDecorationContext {
        is_toplevel: true,
        sovereign: true,
        resizable: true,
        deletable: true,
        maximized: false,
        window_icon_available: true,
        application_menu_available: true,
        shell_shows_application_menu: false,
    }
}

fn kinds(bar: &HeaderBar, context: HeaderBarDecorationContext) -> Vec<HeaderBarDecorationKind> {
    bar.capture_decorations(context, None)
        .items()
        .iter()
        .map(|item| item.kind)
        .collect()
}

#[test]
fn decoration_layouts_parse_exact_tokens_qualify_controls_and_default_to_windows_order() {
    use HeaderBarDecorationKind::{Close, Icon, Maximize, Menu, Minimize};
    let bar = HeaderBar::new().unwrap();
    bar.set_show_close_button(true);
    let default = bar.capture_decorations(context(), None);
    assert_eq!(
        default.layout_source(),
        HeaderBarDecorationLayoutSource::WindowsDefault
    );
    let sides: Vec<_> = default
        .items()
        .iter()
        .map(|item| (item.kind, item.side))
        .collect();
    assert_eq!(
        sides,
        [
            (Minimize, HeaderBarDecorationSide::Right),
            (Maximize, HeaderBarDecorationSide::Right),
            (Close, HeaderBarDecorationSide::Right)
        ]
    );
    bar.set_direction(WidgetLayoutDirection::RightToLeft);
    let rtl: Vec<_> = bar
        .capture_decorations(context(), None)
        .items()
        .iter()
        .map(|item| (item.kind, item.side))
        .collect();
    assert_eq!(
        rtl, sides,
        "the Windows fallback keeps physical-right order in RTL"
    );
    bar.set_direction(WidgetLayoutDirection::LeftToRight);
    let fallback = bar.capture_decorations(context(), Some("close:"));
    assert_eq!(
        fallback.layout_source(),
        HeaderBarDecorationLayoutSource::CallerFallback
    );
    assert_eq!(fallback.items()[0].pack, HeaderBarPack::Start);
    bar.set_decoration_layout(Some("icon,menu,Close,bogus:minimize,close,close,a:close"));
    assert!(bar.decoration_layout_set(), "setting a layout selects it");
    let parsed = bar.capture_decorations(context(), Some("ignored"));
    assert_eq!(
        parsed.layout_source(),
        HeaderBarDecorationLayoutSource::Override
    );
    let items: Vec<_> = parsed
        .items()
        .iter()
        .map(|item| (item.kind, item.pack, item.token_index))
        .collect();
    assert_eq!(
        items,
        [
            (Icon, HeaderBarPack::Start, 0),
            (Menu, HeaderBarPack::Start, 1),
            (Minimize, HeaderBarPack::End, 0),
            (Close, HeaderBarPack::End, 1),
            (Close, HeaderBarPack::End, 2)
        ],
        "exact case, unknown names skipped, duplicates kept, only the first colon splits"
    );
    let mut limited = context();
    limited.sovereign = false;
    assert_eq!(
        kinds(&bar, limited),
        [Close, Close],
        "non-sovereign keeps only close"
    );
    let mut no_menu = context();
    no_menu.shell_shows_application_menu = true;
    no_menu.window_icon_available = false;
    assert_eq!(kinds(&bar, no_menu), [Minimize, Close, Close]);
    let mut fixed = context();
    fixed.deletable = false;
    assert_eq!(kinds(&bar, fixed), [Icon, Menu, Minimize]);
    let mut child = context();
    child.is_toplevel = false;
    assert!(
        kinds(&bar, child).is_empty(),
        "non-toplevel bars plan nothing"
    );
    bar.set_decoration_layout(Some(""));
    assert!(
        kinds(&bar, context()).is_empty(),
        "an empty override suppresses controls"
    );
    bar.set_decoration_layout_set(false);
    assert_eq!(
        bar.decoration_layout().as_deref(),
        Some(""),
        "unselecting keeps the raw override"
    );
    assert_eq!(
        bar.capture_decorations(context(), None).layout_source(),
        HeaderBarDecorationLayoutSource::WindowsDefault
    );
    bar.set_show_close_button(false);
    assert!(
        kinds(&bar, context()).is_empty(),
        "no controls without show-close-button"
    );
    bar.widget().destroy();
    bar.set_decoration_layout(Some("close"));
    assert_eq!(
        bar.decoration_layout().as_deref(),
        Some(""),
        "terminal destroy keeps it"
    );
}
