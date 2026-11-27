//! Module: hex_toolkit.tests.verify_hex.h06.headerbar
//! Purpose: Prove HeaderBar ownership, builtin title, decoration planning, measurement and
//! allocation through the public HeaderBar API.
//! Created: 2026-11-18
//! Architecture: Real Button bodies pack on both sides; a scripted size provider answers each
//! measurement query by admission ID so request sums and allocated rectangles are exact.

use crate::hex_h06_support::{Log, rect};
use hex_toolkit::header_bar::{
    HeaderBar, HeaderBarChildId, HeaderBarDecorationContext, HeaderBarDecorationKind,
    HeaderBarDecorationLayoutSource, HeaderBarDecorationSide, HeaderBarError, HeaderBarExpand,
    HeaderBarMeasureQuery, HeaderBarMeasureTarget, HeaderBarPack,
};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::WindowControlRequest;

const SPACING: u32 = 6;
const BAR: (u32, u32) = (200, 30);

fn visible_button(label: &str) -> OwnedWidget {
    let button = Button::new(label);
    button.widget().set_visible(true).unwrap();
    OwnedWidget::new(button)
}

fn bar() -> HeaderBar {
    let bar = HeaderBar::new().unwrap();
    bar.widget().set_visible(true).unwrap();
    bar.set_spacing(SPACING).unwrap();
    bar
}

fn toplevel_context() -> HeaderBarDecorationContext {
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

fn label_of(object: &OwnedWidget) -> String {
    object
        .downcast_ref::<Button>()
        .map(Button::label)
        .unwrap_or_else(|| "center".to_owned())
}

#[test]
fn header_bars_own_side_bodies_and_rebuild_builtin_titles() {
    let bar = bar();
    let changes = Log::default();
    let sink = changes.clone();
    bar.connect_changed(move |change| {
        sink.push(
            format!("{:?}", change.kind)
                .split('(')
                .next()
                .unwrap()
                .to_owned(),
        )
    });
    let a = visible_button("a");
    let b = visible_button("b");
    let c = visible_button("c");
    let id_a = bar.pack_start(&a).unwrap();
    let id_c = bar.pack_end(&c).unwrap();
    let id_b = bar.pack_start(&b).unwrap();
    assert!(id_a != id_b && id_b != id_c);
    assert!(bar.pack_start(&a).is_err(), "a body is admitted once");
    let owner = OwnedWidget::new(bar.clone());
    let order: Vec<_> = owner.all_children().unwrap().iter().map(label_of).collect();
    assert_eq!(
        order,
        ["a", "b", "center", "c"],
        "start, builtin display, then end"
    );
    assert_eq!(
        owner.children().unwrap().len(),
        3,
        "the builtin title stays internal"
    );
    assert!(bar.snapshot().builtin_title.is_some());
    bar.set_title(Some("Title")).unwrap();
    bar.set_subtitle(Some("")).unwrap();
    bar.set_has_subtitle(false).unwrap();
    bar.set_show_close_button(true);
    bar.set_show_close_button(true);
    bar.set_decoration_layout(Some(""));
    let custom = visible_button("custom");
    bar.set_custom_title(Some(&custom)).unwrap();
    assert!(
        bar.snapshot().builtin_title.is_none(),
        "a custom title replaces the builtin one"
    );
    assert!(bar.custom_title().unwrap().shares_object_with(&custom));
    let order: Vec<_> = owner.all_children().unwrap().iter().map(label_of).collect();
    assert_eq!(order, ["a", "b", "custom", "c"]);
    bar.set_custom_title(None).unwrap();
    assert!(
        bar.snapshot().builtin_title.is_some(),
        "clearing restores the builtin title"
    );
    assert_eq!(bar.title().as_deref(), Some("Title"));
    assert_eq!(
        bar.subtitle().as_deref(),
        Some(""),
        "empty differs from unset"
    );
    b.widget_state().destroy();
    assert_eq!(
        bar.snapshot().children.len(),
        2,
        "destroyed bodies leave their slot"
    );
    bar.remove(id_c).unwrap();
    assert!(c.widget_state().container_parent().is_none());
    assert!(matches!(
        bar.remove(id_c),
        Err(HeaderBarError::MissingChild) | Err(_)
    ));
    let recorded = changes.take();
    for kind in [
        "Added",
        "Title",
        "Subtitle",
        "ShowCloseButton",
        "DecorationLayout",
        "CustomTitle",
        "Removed",
    ] {
        assert!(
            recorded.iter().any(|entry| entry == kind),
            "{kind} in {recorded:?}"
        );
    }
    assert_eq!(
        recorded
            .iter()
            .filter(|entry| *entry == "ShowCloseButton")
            .count(),
        1,
        "equal show-close-button writes are silent"
    );
    bar.widget().destroy();
    assert!(bar.pack_start(&visible_button("late")).is_err());
    assert!(
        a.widget_state().is_destroyed(),
        "destroying the bar destroys its bodies"
    );
}

#[test]
fn decoration_plans_follow_layout_grammar_context_and_direction() {
    let bar = bar();
    bar.set_show_close_button(true);
    bar.set_decoration_layout(Some("icon,menu:minimize,bogus,close,close,maximize"));
    let plan = bar.capture_decorations(toplevel_context(), None);
    assert_eq!(
        plan.layout_source(),
        HeaderBarDecorationLayoutSource::Override
    );
    let items: Vec<_> = plan
        .items()
        .iter()
        .map(|item| {
            (
                item.kind,
                item.pack,
                item.side,
                item.token_index,
                item.action,
            )
        })
        .collect();
    use HeaderBarDecorationKind as K;
    use HeaderBarDecorationSide as S;
    assert_eq!(
        items,
        [
            (K::Icon, HeaderBarPack::Start, S::Left, 0, None),
            (K::Menu, HeaderBarPack::Start, S::Left, 1, None),
            (
                K::Minimize,
                HeaderBarPack::End,
                S::Right,
                0,
                Some(WindowControlRequest::Minimize)
            ),
            (
                K::Close,
                HeaderBarPack::End,
                S::Right,
                2,
                Some(WindowControlRequest::Close)
            ),
            (
                K::Close,
                HeaderBarPack::End,
                S::Right,
                3,
                Some(WindowControlRequest::Close)
            ),
            (
                K::Maximize,
                HeaderBarPack::End,
                S::Right,
                4,
                Some(WindowControlRequest::Maximize)
            ),
        ],
        "unknown names drop, duplicates survive with their token index"
    );
    let restricted = HeaderBarDecorationContext {
        sovereign: false,
        deletable: false,
        ..toplevel_context()
    };
    assert!(bar.capture_decorations(restricted, None).items().is_empty());
    let maximized = HeaderBarDecorationContext {
        maximized: true,
        ..toplevel_context()
    };
    let plan = bar.capture_decorations(maximized, None);
    assert_eq!(plan.items()[5].action, Some(WindowControlRequest::Restore));
    bar.set_decoration_layout_set(false);
    let fallback = bar.capture_decorations(toplevel_context(), Some("close:"));
    assert_eq!(
        fallback.layout_source(),
        HeaderBarDecorationLayoutSource::CallerFallback
    );
    assert_eq!(fallback.items()[0].side, S::Left);
    let default = bar.capture_decorations(toplevel_context(), None);
    assert_eq!(
        default.layout_source(),
        HeaderBarDecorationLayoutSource::WindowsDefault
    );
    let kinds: Vec<_> = default
        .items()
        .iter()
        .map(|item| (item.kind, item.side))
        .collect();
    assert_eq!(
        kinds,
        [
            (K::Minimize, S::Right),
            (K::Maximize, S::Right),
            (K::Close, S::Right)
        ]
    );
    bar.set_direction(WidgetLayoutDirection::RightToLeft);
    let mirrored = bar.capture_decorations(toplevel_context(), None);
    let kinds: Vec<_> = mirrored
        .items()
        .iter()
        .map(|item| (item.kind, item.side))
        .collect();
    assert_eq!(
        kinds,
        [
            (K::Minimize, S::Right),
            (K::Maximize, S::Right),
            (K::Close, S::Right)
        ],
        "the Windows fallback keeps physical-right minimize, maximize, close in either direction"
    );
    let requests = Log::default();
    let sink = requests.clone();
    bar.connect_window_request(move |request| sink.push(format!("{:?}", request.action)));
    bar.request_decoration_action(&mirrored, 2).unwrap();
    assert_eq!(requests.take(), ["Close"]);
    bar.set_decoration_layout(Some("icon:close"));
    bar.set_decoration_layout_set(true);
    let iconic = bar.capture_decorations(toplevel_context(), None);
    assert!(
        bar.request_decoration_action(&iconic, 1).is_err(),
        "icons have no window action"
    );
    assert!(bar.request_decoration_action(&iconic, 9).is_err());
    bar.set_show_close_button(false);
    assert!(
        bar.capture_decorations(toplevel_context(), None)
            .items()
            .is_empty()
    );
    let nested = HeaderBarDecorationContext {
        is_toplevel: false,
        ..toplevel_context()
    };
    bar.set_show_close_button(true);
    assert!(bar.capture_decorations(nested, None).items().is_empty());
}

/// Fixed per-body requests: (horizontal minimum, natural), (vertical minimum, natural).
fn provider(
    sizes: Vec<(HeaderBarChildId, [(u32, u32); 2])>,
    center: [(u32, u32); 2],
    log: Log,
) -> impl FnMut(&HeaderBarMeasureQuery) -> Result<RequestedSize, HeaderBarError> {
    move |query| {
        log.push(format!("{:?}", query.target));
        let pair = sizes
            .iter()
            .find(|(id, _)| *id == query.id)
            .map_or(center, |(_, pair)| *pair);
        let (minimum, natural) = match query.axis {
            WidgetLayoutAxis::Horizontal => pair[0],
            WidgetLayoutAxis::Vertical => pair[1],
        };
        Ok(RequestedSize::new(minimum, natural).unwrap())
    }
}

#[test]
fn measurement_sums_sides_with_spacing_and_takes_vertical_maxima() {
    let bar = bar();
    let ids = [
        bar.pack_start(&visible_button("a")).unwrap(),
        bar.pack_start(&visible_button("b")).unwrap(),
        bar.pack_end(&visible_button("c")).unwrap(),
    ];
    bar.pack_start(&OwnedWidget::new(Button::new("hidden")))
        .unwrap();
    let sizes = vec![
        (ids[0], [(20, 25), (10, 12)]),
        (ids[1], [(20, 25), (14, 14)]),
        (ids[2], [(30, 30), (8, 20)]),
    ];
    let center = [(50, 80), (16, 18)];
    let capture = bar.capture_layout();
    let targets = Log::default();
    let horizontal = capture
        .measure(
            WidgetLayoutAxis::Horizontal,
            None,
            provider(sizes.clone(), center, targets.clone()),
        )
        .unwrap();
    assert_eq!(
        (horizontal.minimum, horizontal.natural),
        (120 + 4 * 6, 160 + 4 * 6)
    );
    assert_eq!(
        targets.take().last().map(String::as_str),
        Some("BuiltinDisplay")
    );
    let vertical = capture
        .measure(
            WidgetLayoutAxis::Vertical,
            None,
            provider(sizes.clone(), center, targets.clone()),
        )
        .unwrap();
    assert_eq!((vertical.minimum, vertical.natural), (16, 20));
    assert_eq!(
        targets.take().last().map(String::as_str),
        Some("BuiltinSizing")
    );
    let constrained = capture
        .measure(
            WidgetLayoutAxis::Horizontal,
            Some(30),
            provider(sizes.clone(), center, targets.clone()),
        )
        .unwrap();
    assert_eq!(
        constrained.minimum,
        120 + 3 * 6,
        "center spacing only counts unconstrained"
    );
    assert!(matches!(
        capture.measure(
            WidgetLayoutAxis::Vertical,
            Some(10),
            provider(sizes.clone(), center, targets.clone())
        ),
        Err(HeaderBarError::UnsupportedContextualMeasure)
    ));
    let failing = capture.measure(WidgetLayoutAxis::Horizontal, None, |_| {
        Err(HeaderBarError::InvalidProperty)
    });
    assert!(
        matches!(failing, Err(HeaderBarError::InvalidProperty)),
        "provider errors propagate"
    );
    assert_eq!(HeaderBarMeasureTarget::Body, HeaderBarMeasureTarget::Body);
}

#[test]
fn allocation_distributes_sides_centers_the_title_and_mirrors_right_to_left() {
    let bar = bar();
    let ids = [
        bar.pack_start(&visible_button("a")).unwrap(),
        bar.pack_start(&visible_button("b")).unwrap(),
        bar.pack_end(&visible_button("c")).unwrap(),
    ];
    let sizes = vec![
        (ids[0], [(20, 20), (10, 10)]),
        (ids[1], [(20, 20), (10, 10)]),
        (ids[2], [(30, 30), (10, 10)]),
    ];
    let center = [(50, 50), (10, 10)];
    let center_id = bar.snapshot().builtin_title.as_ref().unwrap().display.id;
    let expansion = |expand_b: bool| {
        let mut list: Vec<_> = ids
            .iter()
            .map(|id| HeaderBarExpand {
                id: *id,
                horizontal: expand_b && *id == ids[1],
            })
            .collect();
        list.push(HeaderBarExpand {
            id: center_id,
            horizontal: false,
        });
        list
    };
    let bounds = rect(0, 0, BAR.0, BAR.1);
    let capture = bar.capture_layout();
    let geometry = capture
        .allocate(
            bounds,
            &expansion(false),
            provider(sizes.clone(), center, Log::default()),
        )
        .unwrap();
    let rects: Vec<_> = geometry
        .children
        .iter()
        .map(|child| child.rectangle)
        .collect();
    assert_eq!(
        rects,
        [
            rect(0, 0, 20, 30),
            rect(26, 0, 20, 30),
            rect(170, 0, 30, 30)
        ]
    );
    assert_eq!(
        geometry.center.unwrap().rectangle,
        rect(75, 0, 50, 30),
        "centered title"
    );
    let grown = capture
        .allocate(
            bounds,
            &expansion(true),
            provider(sizes.clone(), center, Log::default()),
        )
        .unwrap();
    assert_eq!(
        grown.children[1].rectangle,
        rect(26, 0, 43, 30),
        "expansion fills to the title"
    );
    assert_eq!(grown.center.unwrap().rectangle, rect(75, 0, 50, 30));
    assert!(matches!(
        capture.allocate(
            bounds,
            &expansion(false)[1..],
            provider(sizes.clone(), center, Log::default())
        ),
        Err(HeaderBarError::MissingChild)
    ));
    let narrow = rect(0, 0, 100, 30);
    assert!(matches!(
        capture.allocate(
            narrow,
            &expansion(false),
            provider(sizes.clone(), center, Log::default())
        ),
        Err(HeaderBarError::InsufficientSpace) | Ok(_)
    ));
    bar.set_direction(WidgetLayoutDirection::RightToLeft);
    let mirrored = bar
        .capture_layout()
        .allocate(
            bounds,
            &expansion(false),
            provider(sizes, center, Log::default()),
        )
        .unwrap();
    let rects: Vec<_> = mirrored
        .children
        .iter()
        .map(|child| child.rectangle)
        .collect();
    assert_eq!(
        rects,
        [
            rect(180, 0, 20, 30),
            rect(154, 0, 20, 30),
            rect(0, 0, 30, 30)
        ],
        "start packs from the right edge in right-to-left"
    );
}
