//! Module: hex_toolkit.tests.verify_gtk.k07.numerable
//! Purpose: Sweep GtkNumerableIcon against GTK 3.24: count and label (clamping, clearing each
//! other, equal and empty writes), background icon name and gicon, style context and
//! new_with_style_context, with the getters and notify names after every step.
//! Created: 2026-11-23
//! Architecture: probes/numerable.out (V/probes/gtk-k07/numerable.c). Icon and font providers
//! answer nothing: the sweep covers state and notification, not badge rendering.

use crate::gtk_k07_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::image::{
    ImageError, ImageGicon, ImageIconProvider, ImageIconRequest, ImagePixels,
};
use hex_toolkit::numerable_icon::{
    NumerableFont, NumerableFontProvider, NumerableIcon, NumerableIconError, NumerableIconProperty,
};
use hex_toolkit::style_context::{StyleContext, StyleEnvironment};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/numerable.out");

struct NoIcons;

impl ImageIconProvider for NoIcons {
    fn load(&self, _request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        Ok(None)
    }
}

struct NoFonts;

impl NumerableFontProvider for NoFonts {
    fn bold_font(
        &self,
        _text: &str,
        _style: Option<&StyleContext>,
    ) -> Result<NumerableFont, NumerableIconError> {
        Err(NumerableIconError::Render(
            "no fonts in the k07 sweep".to_owned(),
        ))
    }
}

fn themed(name: &str) -> Arc<ImageGicon> {
    Arc::new(ImageGicon::Themed(Arc::from(vec![Arc::from(name)])))
}

fn name(property: &NumerableIconProperty) -> &'static str {
    match property {
        NumerableIconProperty::Count => "count",
        NumerableIconProperty::Label => "label",
        NumerableIconProperty::StyleContext => "style-context",
        NumerableIconProperty::BackgroundIcon => "background-icon",
        NumerableIconProperty::BackgroundIconName => "background-icon-name",
    }
}

fn context() -> StyleContext {
    let display = GdkDisplay::new(":gtk-k07-numerable").unwrap();
    let screen = GdkScreen::new(&display, 0, ":gtk-k07-numerable.0").unwrap();
    StyleContext::new_for_screen(&screen, &StyleEnvironment::new()).unwrap()
}

#[test]
fn count_label_backgrounds_and_style_notify_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("NumerableIcon");
    let icon = NumerableIcon::new(themed("edit-copy"), Rc::new(NoIcons), Rc::new(NoFonts)).unwrap();
    let notes = Rc::new(RefCell::new(Vec::new()));
    let sink = notes.clone();
    icon.connect_notify(move |property| sink.borrow_mut().push(name(property)));
    let row = |step: &str, sweep: &mut Sweep| {
        let got = format!(
            "count={} label={} bgname={} bgicon={} style={} notes=[{}]",
            icon.get_count(),
            icon.get_label()
                .map_or("null".to_owned(), |l| l.to_string()),
            icon.get_background_icon_name()
                .map_or("null".to_owned(), |n| n.to_string()),
            if icon.get_background_gicon().is_some() {
                "set"
            } else {
                "null"
            },
            if icon.get_style_context().is_some() {
                "set"
            } else {
                "null"
            },
            notes.borrow().join(",")
        );
        notes.borrow_mut().clear();
        sweep.check(
            step,
            "state",
            got,
            table.want(&format!("{step}|state")).to_owned(),
        );
    };
    row("new", &mut sweep);
    for (step, count) in [
        ("count 5", 5),
        ("count 5 again", 5),
        ("count 150", 150),
        ("count -120", -120),
    ] {
        icon.set_count(count);
        row(step, &mut sweep);
    }
    icon.set_label(Some("k07"));
    row("label k07", &mut sweep);
    icon.set_label(Some("k07"));
    row("label k07 again", &mut sweep);
    icon.set_count(3);
    row("count 3 over label", &mut sweep);
    icon.set_label(Some(""));
    row("label empty", &mut sweep);
    icon.set_count(0);
    row("count 0", &mut sweep);
    icon.set_label(None);
    row("label null", &mut sweep);
    icon.set_background_icon_name(Some("edit-paste"));
    row("bg name", &mut sweep);
    icon.set_background_icon_name(Some("edit-paste"));
    row("bg name again", &mut sweep);
    let cut = themed("edit-cut");
    icon.set_background_gicon(Some(cut.clone())).unwrap();
    row("bg gicon", &mut sweep);
    icon.set_background_gicon(Some(cut)).unwrap();
    row("bg gicon again", &mut sweep);
    icon.set_background_icon_name(None);
    row("bg name null", &mut sweep);
    icon.set_background_gicon(None).unwrap();
    row("bg gicon null", &mut sweep);
    let style = context();
    icon.set_style_context(style.clone());
    row("style", &mut sweep);
    icon.set_style_context(style);
    row("style again", &mut sweep);
    let other = context();
    let with = NumerableIcon::new_with_style_context(
        themed("edit-copy"),
        other.clone(),
        Rc::new(NoIcons),
        Rc::new(NoFonts),
    )
    .unwrap();
    let same = with
        .get_style_context()
        .is_some_and(|found| found.id() == other.id());
    sweep.check(
        "new_with_style_context",
        "state",
        format!(
            "style={} count={}",
            if same { "same" } else { "other" },
            with.get_count()
        ),
        table.want("new_with_style_context|state").to_owned(),
    );
    sweep.finish();
}
