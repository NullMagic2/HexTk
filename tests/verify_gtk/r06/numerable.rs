//! Module: hex_toolkit.tests.verify_gtk.r06.numerable
//! Purpose: Check GtkNumerableIcon lifecycles against GTK 3.24 (it has no destroy): the icon
//! after its base icon handle is released; with the style context of a label that is mapped,
//! destroyed, or whose toplevel is destroyed; with a standalone context the caller released.
//! Every typed setter and every property write runs in each state, with the getters, property
//! reads and notify names after it.
//! Created: 2026-11-28
//! Architecture: probes/numerable.out (V/probes/gtk2-r06/numerable.c). Icon and font providers
//! answer nothing: the sweep covers state and notification, not badge rendering (as k07).

use crate::gtk_r06_support::{KEY_FIELDS, Subject};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::image::{
    ImageError, ImageGicon, ImageIconProvider, ImageIconRequest, ImagePixels,
};
use hex_toolkit::numerable_icon::{
    NumerableFont, NumerableFontProvider, NumerableIcon, NumerableIconError, NumerableIconProperty,
    NumerableIconPropertyValue,
};
use hex_toolkit::style_context::{StyleContext, StyleEnvironment};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/numerable.out");
/// The count property's GParamSpec range is -99..99; 150 is refused unchanged.
const OUT_OF_RANGE: i32 = 150;
/// Misuse GTK only warns about (k04 lesson): g_object_set with an out-of-range count warns,
/// keeps the value and still notifies "count"; HexTk refuses the write with no notify.
const OUT_OF_RANGE_STEP: &str = "property count 150";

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
            "no fonts in the r06 sweep".to_owned(),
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

fn standalone() -> StyleContext {
    let display = GdkDisplay::new(":gtk2-r06-numerable").unwrap();
    let screen = GdkScreen::new(&display, 0, ":gtk2-r06-numerable.0").unwrap();
    StyleContext::new_for_screen(&screen, &StyleEnvironment::new()).unwrap()
}

fn text(value: Option<Arc<str>>) -> String {
    value.map_or("null".to_owned(), |value| value.to_string())
}

fn set(present: bool) -> &'static str {
    if present { "set" } else { "null" }
}

struct Watched {
    icon: NumerableIcon,
    notes: Rc<RefCell<Vec<&'static str>>>,
}

impl Watched {
    fn new(icon: NumerableIcon) -> Self {
        let notes = Rc::new(RefCell::new(Vec::new()));
        let sink = notes.clone();
        icon.connect_notify(move |property| sink.borrow_mut().push(name(property)));
        Self { icon, notes }
    }

    fn row(&self) -> String {
        let icon = &self.icon;
        let row = format!(
            "count={} label={} bgname={} bgicon={} style={} notes=[{}]",
            icon.get_count(),
            text(icon.get_label()),
            text(icon.get_background_icon_name()),
            set(icon.get_background_gicon().is_some()),
            set(icon.get_style_context().is_some()),
            self.notes.borrow().join(",")
        );
        self.notes.borrow_mut().clear();
        row
    }

    fn properties(&self) -> String {
        use NumerableIconPropertyValue as V;
        let read = |property| self.icon.property(property);
        let count = match read(NumerableIconProperty::Count) {
            V::Count(count) => count,
            _ => i32::MIN,
        };
        let label = match read(NumerableIconProperty::Label) {
            V::Label(label) => text(label),
            _ => "?".to_owned(),
        };
        let bgname = match read(NumerableIconProperty::BackgroundIconName) {
            V::BackgroundIconName(name) => text(name),
            _ => "?".to_owned(),
        };
        let bgicon = match read(NumerableIconProperty::BackgroundIcon) {
            V::BackgroundIcon(icon) => set(icon.is_some()),
            _ => "?",
        };
        let style = match read(NumerableIconProperty::StyleContext) {
            V::StyleContext(style) => set(style.is_some()),
            _ => "?",
        };
        format!("count={count} label={label} bgname={bgname} bgicon={bgicon} style={style}")
    }
}

/// The probe's sweep(): typed setters, then property writes, each with its row.
fn sweep_state(sweep: &mut Sweep, table: &ProbeTable, state: &str, watched: &Watched) {
    let icon = &watched.icon;
    let mut check = |step: &str, got: String| {
        let key = format!("{state}|{step}");
        let mut want = table.want(&key).to_owned();
        if step == OUT_OF_RANGE_STEP {
            want = want.replace("notes=[count]", "notes=[]");
        }
        sweep.check(&key, "probe", got, want);
    };
    check("start", watched.row());
    let properties = table.values(&format!("{state}|properties"));
    sweep_properties(&mut check, watched, properties.first().copied());
    icon.set_count(7);
    check("set_count", watched.row());
    icon.set_label(Some("r06"));
    check("set_label", watched.row());
    icon.set_background_icon_name(Some("edit-paste"));
    check("set_background_icon_name", watched.row());
    let cut = themed("edit-cut");
    icon.set_background_gicon(Some(cut.clone())).unwrap();
    check("set_background_gicon", watched.row());
    let other = standalone();
    icon.set_style_context(other.clone());
    check("set_style_context", watched.row());
    use NumerableIconPropertyValue as V;
    let mut write = |step: &str, property, value| {
        let _ = icon.set_property(property, value);
        check(step, watched.row());
    };
    write("property count", NumerableIconProperty::Count, V::Count(9));
    write(
        "property count 150",
        NumerableIconProperty::Count,
        V::Count(OUT_OF_RANGE),
    );
    write(
        "property label",
        NumerableIconProperty::Label,
        V::Label(Some(Arc::from("p06"))),
    );
    write(
        "property background-icon-name",
        NumerableIconProperty::BackgroundIconName,
        V::BackgroundIconName(Some(Arc::from("edit-find"))),
    );
    write(
        "property background-icon",
        NumerableIconProperty::BackgroundIcon,
        V::BackgroundIcon(Some(cut)),
    );
    write(
        "property style-context",
        NumerableIconProperty::StyleContext,
        V::StyleContext(Some(other)),
    );
    let last = properties.last().copied();
    let got = watched.properties();
    sweep.check(
        &format!("{state}|properties"),
        "end",
        Some(got.as_str()),
        last,
    );
}

fn sweep_properties(check: &mut impl FnMut(&str, String), watched: &Watched, want: Option<&str>) {
    let got = watched.properties();
    if want.is_some() {
        check("properties", got);
    }
}

#[test]
fn numerable_icons_take_writes_in_every_owner_state_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("numerable icon lifecycle");
    let base = themed("edit-copy");
    let icon = NumerableIcon::new(base.clone(), Rc::new(NoIcons), Rc::new(NoFonts)).unwrap();
    drop(base);
    sweep_state(&mut sweep, &table, "base released", &Watched::new(icon));
    for (state, phase) in [
        ("label mapped", Phase::Mapped),
        ("label destroyed", Phase::Destroyed),
        ("owner dropped", Phase::OwnerDropped),
    ] {
        let subject = Subject::new(&scene, Phase::Mapped);
        let icon = NumerableIcon::new_with_style_context(
            themed("edit-copy"),
            subject.context.clone(),
            Rc::new(NoIcons),
            Rc::new(NoFonts),
        )
        .unwrap();
        let watched = Watched::new(icon);
        match phase {
            Phase::Destroyed => subject.label.widget().destroy(),
            Phase::OwnerDropped => subject.placed.window().unwrap().widget().destroy(),
            _ => {}
        }
        sweep_state(&mut sweep, &table, state, &watched);
    }
    let icon = NumerableIcon::new(themed("edit-copy"), Rc::new(NoIcons), Rc::new(NoFonts)).unwrap();
    let watched = Watched::new(icon);
    let context = standalone();
    watched.icon.set_style_context(context.clone());
    drop(context);
    watched.notes.borrow_mut().clear();
    sweep_state(&mut sweep, &table, "context released", &watched);
    sweep.finish();
}
