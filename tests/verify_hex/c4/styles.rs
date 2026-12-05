//! Module: hex_toolkit.tests.verify_hex.c4.styles
//! Purpose: Prove StyleContext boundaries: invalid identities, destroyed and dropped sources,
//! inherited insensitivity, watches across parent replacement, reentrant and destroying change
//! callbacks, and Button-bound relief captures for equal and Half writes.
//! Created: 2026-11-30
//! Architecture: Contexts are built for plain WidgetState bodies, a Box child and a Button;
//! typed change observers record causes; captures are read through computed colors.

use crate::hex_h06b_support::{BLUE, Log, RED};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::{CssState, CssStylesheet};
use hex_toolkit::style_context::{StyleChangeCause, StyleContext, StyleContextError};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::widget::{Button, ButtonRelief, Label, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::sync::Arc;

const APPLICATION: u32 = 600;

fn sheet(css: &str) -> Arc<CssStylesheet> {
    Arc::new(CssStylesheet::parse(css, APPLICATION).expect("stylesheet parses"))
}

fn byte(color: hex_toolkit::color::ProfiledColor) -> RgbaPixel {
    color.convert(RgbProfile::Srgb).color.to_pixel()
}

#[test]
fn style_contexts_refuse_invalid_identities_and_derive_disabled_through_ancestors() {
    let widget = WidgetState::new();
    assert!(StyleContext::new(&widget, "", None, &[], CssState::default()).is_err());
    let context = StyleContext::new(&widget, "widget", None, &[], CssState::default()).unwrap();
    assert!(matches!(
        context.set_parent(Some(&context)),
        Err(StyleContextError::ParentCycle)
    ));
    assert!(context.get_parent().is_none());

    // A Label inside an insensitive Box captures :disabled from its ancestor's sensitivity.
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let label = Label::new("x");
    column
        .pack_start(OwnedWidget::new(label.clone()), false, false, 0)
        .unwrap();
    let child = label.widget().get_style_context().unwrap();
    child.add_provider(sheet(
        "label { color: #ff0000; } label:disabled { color: #0000ff; }",
    ));
    assert_eq!(byte(child.capture().unwrap().computed().color), RED);
    column.widget().set_sensitive(false).unwrap();
    assert_eq!(
        byte(child.capture().unwrap().computed().color),
        BLUE,
        "inherited insensitivity disables the descendant"
    );
    column.widget().set_sensitive(true).unwrap();
    assert_eq!(byte(child.capture().unwrap().computed().color), RED);

    // The context holds no widget body: dropping every owner leaves a widget-less handle.
    drop(widget);
    assert!(context.widget().is_none());
    // A context built for an already destroyed widget still answers captures from its own
    // declared node, without synchronizing from the dead widget.
    let dead = WidgetState::new();
    dead.destroy();
    let late = StyleContext::new(&dead, "widget", None, &["x"], CssState::default()).unwrap();
    late.add_provider(sheet("widget.x { color: #0000ff; }"));
    assert_eq!(byte(late.capture().unwrap().computed().color), BLUE);
}

#[test]
fn watches_and_change_callbacks_survive_parent_replacement_reentry_and_destroy() {
    let child = StyleContext::new_standalone().unwrap();
    let first = StyleContext::new_standalone().unwrap();
    let second = StyleContext::new_standalone().unwrap();
    child.set_parent(Some(&first)).unwrap();
    let watched = Log::default();
    let sink = watched.clone();
    let watch = child.watch_path(move |change| sink.push(format!("{:?}", change.cause)));
    first.invalidate();
    assert_eq!(watched.take(), ["Explicit"]);
    // Parent replacement needs a new watch: the old one keeps observing the captured path.
    child.set_parent(Some(&second)).unwrap();
    watched.take();
    second.invalidate();
    assert!(watched.take().is_empty(), "the new parent is not watched");
    first.invalidate();
    assert_eq!(watched.take(), ["Explicit"], "the old ancestor still is");
    drop(watch);
    first.invalidate();
    child.invalidate();
    assert!(watched.take().is_empty());

    // A callback that disconnects itself runs once; a second disconnect is false.
    let log = Log::default();
    let handler = std::rc::Rc::new(std::cell::Cell::new(None));
    let weak = child.downgrade();
    let (sink, slot) = (log.clone(), handler.clone());
    handler.set(Some(child.connect_changed(move |change| {
        sink.push(format!("once {:?}", change.cause));
        if let (Some(context), Some(id)) = (weak.upgrade(), slot.get()) {
            assert!(context.disconnect_changed(id));
        }
    })));
    child.invalidate();
    child.invalidate();
    assert_eq!(log.take(), ["once Explicit"]);
    assert!(!child.disconnect_changed(handler.get().unwrap()));

    // A callback destroying the context: the reentrant Destroyed is not redelivered and a
    // second destroy stays silent; the context keeps answering captures from its state.
    let weak = child.downgrade();
    let sink = log.clone();
    child.connect_changed(move |change| {
        sink.push(format!("{:?}", change.cause));
        if change.cause == StyleChangeCause::Explicit {
            if let Some(context) = weak.upgrade() {
                context.destroy();
            }
        }
    });
    child.invalidate();
    assert_eq!(log.take(), ["Explicit"]);
    child.destroy();
    assert!(log.take().is_empty(), "destroy stays single");
    assert!(child.capture().is_ok());
}

#[test]
fn button_bound_contexts_ignore_equal_and_half_writes_and_refuse_destroyed_buttons() {
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    let context = StyleContext::new_button(&button, None, &[], CssState::default()).unwrap();
    context.add_provider(sheet(
        "button { color: #ff0000; } button.flat { color: #0000ff; }",
    ));
    let causes = Log::default();
    let sink = causes.clone();
    context.connect_changed(move |change| sink.push(format!("{:?}", change.cause)));
    // An equal write changes nothing; Half resolves to Normal, so it derives no flat class.
    button.set_relief(ButtonRelief::Normal).unwrap();
    assert!(causes.take().is_empty(), "no relief change");
    button.set_relief(ButtonRelief::Half).unwrap();
    causes.take();
    assert_eq!(byte(context.capture().unwrap().computed().color), RED);
    button.set_relief(ButtonRelief::None).unwrap();
    assert!(causes.take().contains(&"ButtonRelief".to_owned()));
    assert_eq!(byte(context.capture().unwrap().computed().color), BLUE);
    // Another Button's relief never reaches this context.
    let other = Button::new("");
    other.set_relief(ButtonRelief::None).unwrap();
    other.set_relief(ButtonRelief::Normal).unwrap();
    assert!(causes.take().is_empty());
    // A destroyed button cannot gain a new bound context, and its existing one refuses.
    button.widget().destroy();
    assert!(StyleContext::new_button(&button, None, &[], CssState::default()).is_err());
    assert!(matches!(
        context.capture(),
        Err(StyleContextError::Destroyed)
    ));
    assert!(button.set_relief(ButtonRelief::None).is_err());
}
