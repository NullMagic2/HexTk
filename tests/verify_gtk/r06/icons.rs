//! Module: hex_toolkit.tests.verify_gtk.r06.icons
//! Purpose: Check IconSource/IconSet/IconFactory, stock and icon-size lifecycles against GTK
//! 3.24: copies outliving freed originals, sets keeping their own source copies, released
//! pixbufs and sets still rendering, defaults keeping counted factories, stock items copied on
//! add and translated through a replaceable function, size registrations and aliases kept.
//! Created: 2026-11-28
//! Architecture: probes/icons.out (V/probes/gtk2-r06/icons.c). An empty set's image-missing
//! fallback cannot be decoded in the probe sandbox, so it is not compared; render_icon with a
//! NULL style crashes GTK 3.24 (named row).

use crate::gtk_r06_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::{
    IconDirection, IconFactories, IconFactory, IconRenderError, IconRenderServices, IconSet,
    IconSize, IconSizes, IconSource, IconState, StockItem, StockRegistry,
};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::style_context::{StyleContext, StyleEnvironment};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/icons.out");
const GDK_CONTROL_MASK: u32 = 1 << 2;
const KEY_K: u32 = 0x6b;
const UNREGISTERED: IconSize = IconSize(100);
/// gtk_icon_set_render_icon with a NULL style crashes GTK 3.24 (probe row "crash"); HexTk
/// refuses the context-less render.
const NULL_STYLE_CRASH: &str = "icon_set_render_icon|null style";

fn pixels() -> Arc<ImagePixels> {
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(4, 3).unwrap(), red).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn context() -> StyleContext {
    let display = GdkDisplay::new(":gtk2-r06-icons").unwrap();
    let screen = GdkScreen::new(&display, 0, ":gtk2-r06-icons.0").unwrap();
    StyleContext::new_for_screen(&screen, &StyleEnvironment::new()).unwrap()
}

fn direction(value: IconDirection) -> i32 {
    match value {
        IconDirection::None => 0,
        IconDirection::LeftToRight => 1,
        IconDirection::RightToLeft => 2,
    }
}

fn source_row(s: &IconSource) -> String {
    format!(
        "dir={} dir_wild={} state={} state_wild={} size={} size_wild={} file={} icon={} pixbuf={}",
        direction(s.get_direction()),
        i32::from(s.get_direction_wildcarded()),
        s.get_state() as i32,
        i32::from(s.get_state_wildcarded()),
        s.get_size().0,
        i32::from(s.get_size_wildcarded()),
        s.get_filename()
            .map_or("null".to_owned(), |path| path.display().to_string()),
        s.get_icon_name().unwrap_or("null"),
        if s.get_pixbuf().is_some() {
            "set"
        } else {
            "null"
        }
    )
}

fn shown(result: Result<Arc<ImagePixels>, IconRenderError>) -> String {
    match result {
        Ok(pixels) => {
            let side = pixels.dimensions();
            format!("{}x{}", side.width(), side.height())
        }
        Err(_) => "null".to_owned(),
    }
}

fn sizes(set: &IconSet, registry: &IconSizes) -> String {
    let sizes: Vec<String> = set
        .get_sizes(registry)
        .iter()
        .map(|size| size.0.to_string())
        .collect();
    format!("[{}]", sizes.join(","))
}

struct Rows<'a> {
    sweep: &'a mut Sweep,
    table: &'a ProbeTable,
}

impl Rows<'_> {
    fn check(&mut self, key: &str, got: impl Into<String>) {
        let want = self.table.want(key).to_owned();
        self.sweep.check(key, "probe", got.into(), want);
    }
}

#[test]
fn sources_sets_and_factories_outlive_their_handles_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("icon source/set/factory lifecycles");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let registry = IconSizes::new();
    let services = IconRenderServices::new(&registry, None);
    let ctx = context();
    let mut s = IconSource::new();
    s.set_filename(Some(Path::new("/k07/a.png"))).unwrap();
    rows.check("icon_source|filename", source_row(&s));
    s.set_icon_name(Some("k07-copy")).unwrap();
    rows.check("icon_source|icon name", source_row(&s));
    let px = pixels();
    s.set_pixbuf(Some(px.clone()));
    drop(px);
    rows.check("icon_source|pixbuf released", source_row(&s));
    s.set_direction(IconDirection::RightToLeft);
    s.set_direction_wildcarded(false);
    s.set_state(IconState::Prelight);
    s.set_state_wildcarded(false);
    s.set_size(IconSize::MENU);
    s.set_size_wildcarded(false);
    rows.check("icon_source|fixed", source_row(&s));
    let mut c = s.copy();
    s.free();
    rows.check("icon_source|copy after free", source_row(&c));
    let set = IconSet::new();
    c.set_state_wildcarded(true);
    c.set_size_wildcarded(true);
    c.set_direction_wildcarded(true);
    set.add_source(&c).unwrap();
    c.set_pixbuf(None);
    c.set_icon_name(None).unwrap();
    rows.check("icon_source|edited after add", source_row(&c));
    rows.check(
        "icon_set_add_source|edited source",
        shown(set.render_icon_pixbuf(&ctx, IconSize::MENU, &services)),
    );
    c.free();
    rows.check(
        "icon_set_add_source|source freed",
        format!(
            "{} sizes={}",
            shown(set.render_icon_pixbuf(&ctx, IconSize::BUTTON, &services)),
            sizes(&set, &registry)
        ),
    );

    let px = pixels();
    let from = IconSet::new_from_pixbuf(px.clone());
    drop(px);
    rows.check(
        "icon_set_new_from_pixbuf|pixbuf released",
        format!(
            "{} sizes={}",
            shown(from.render_icon_pixbuf(&ctx, IconSize::MENU, &services)),
            sizes(&from, &registry)
        ),
    );
    let copy = from.copy();
    let second = from.r#ref();
    from.unref();
    rows.check(
        "icon_set_ref|after unref",
        shown(second.render_icon_pixbuf(&ctx, IconSize::DIALOG, &services)),
    );
    second.unref();
    rows.check(
        "icon_set_copy|original released",
        format!(
            "{} sizes={}",
            shown(copy.render_icon_pixbuf(&ctx, IconSize::SMALL_TOOLBAR, &services)),
            sizes(&copy, &registry)
        ),
    );
    let surface = copy.render_icon_surface(&ctx, IconSize::MENU, 1, None, &services);
    rows.check(
        "icon_set_render_icon_surface|copy",
        surface.map_or("null".to_owned(), |surface| {
            let side = surface.dimensions();
            format!("{}x{}", side.width(), side.height())
        }),
    );
    let render = |size| {
        shown(copy.render_icon(
            Some(&ctx),
            IconDirection::LeftToRight,
            IconState::Normal,
            size,
            &services,
        ))
    };
    rows.check("icon_set_render_icon|new style", render(IconSize::MENU));
    rows.check("icon_set_render_icon|size -1", render(IconSize::NATURAL));
    rows.check(
        "icon_set_render_icon|unregistered size",
        render(UNREGISTERED),
    );
    let no_style = shown(copy.render_icon(
        None,
        IconDirection::LeftToRight,
        IconState::Normal,
        IconSize::MENU,
        &services,
    ));
    rows.sweep.check(
        NULL_STYLE_CRASH,
        "refused without a style",
        (no_style.as_str(), table.want(NULL_STYLE_CRASH)),
        ("null", "crash"),
    );

    let defaults = IconFactories::new();
    let factory = IconFactory::new(&defaults);
    factory.add("k07-stock", &copy).unwrap();
    copy.unref();
    let found = factory.lookup("k07-stock");
    rows.check(
        "icon_factory_lookup|set released",
        match &found {
            Some(set) => format!(
                "set {}",
                shown(set.render_icon_pixbuf(&ctx, IconSize::MENU, &services))
            ),
            None => "null -".to_owned(),
        },
    );
    let present = |set: Option<IconSet>| if set.is_some() { "set" } else { "null" };
    factory.add_default(&defaults);
    rows.check(
        "icon_factory_lookup_default|added",
        present(defaults.lookup_default("k07-stock")),
    );
    factory.add("k07-later", &IconSet::new()).unwrap();
    rows.check(
        "icon_factory_lookup_default|added after default",
        present(defaults.lookup_default("k07-later")),
    );
    factory.remove_default(&defaults);
    rows.check(
        "icon_factory_lookup_default|removed",
        present(defaults.lookup_default("k07-stock")),
    );
    rows.check(
        "icon_factory_lookup|after remove_default",
        present(factory.lookup("k07-stock")),
    );
    factory.add_default(&defaults);
    factory.add_default(&defaults);
    factory.remove_default(&defaults);
    rows.check(
        "icon_factory_lookup_default|added twice removed once",
        present(defaults.lookup_default("k07-stock")),
    );
    sweep.finish();
}

struct Released(Rc<Cell<i32>>);

impl Drop for Released {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

fn item(
    id: &str,
    label: Option<&str>,
    modifier: u32,
    keyval: u32,
    domain: Option<&str>,
) -> StockItem {
    StockItem {
        stock_id: id.to_owned(),
        label: label.map(str::to_owned),
        modifier,
        keyval,
        translation_domain: domain.map(str::to_owned),
    }
}

fn leaked(items: Vec<StockItem>) -> &'static [StockItem] {
    Box::leak(items.into_boxed_slice())
}

#[test]
fn stock_items_and_icon_sizes_keep_their_registrations_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("stock and icon size lifecycles");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let stock = StockRegistry::new();
    let heap = vec![item("k07-heap", Some("_Heap"), 0, 0, Some("k07-dom"))];
    stock.add(&heap).unwrap();
    drop(heap);
    let label = |id: &str| {
        stock.lookup(id).map_or("-".to_owned(), |item| {
            item.label.unwrap_or_else(|| "null".to_owned())
        })
    };
    rows.check(
        "stock_add|caller freed",
        format!(
            "{} {}",
            stock.lookup("k07-heap").is_some(),
            label("k07-heap")
        ),
    );
    stock
        .add_static(leaked(vec![item(
            "k07-item",
            Some("_K07"),
            GDK_CONTROL_MASK,
            KEY_K,
            Some("k07-dom"),
        )]))
        .unwrap();
    let found = stock.lookup("k07-item");
    rows.check(
        "stock_add_static|lookup",
        found
            .as_ref()
            .map_or("false - mod=0 key=0".to_owned(), |item| {
                format!(
                    "true {} mod={} key={}",
                    item.label.as_deref().unwrap_or("null"),
                    item.modifier,
                    item.keyval
                )
            }),
    );
    let released = Rc::new(Cell::new(0));
    let guard = Released(released.clone());
    stock
        .set_translate_func(
            "k07-dom",
            Some(Rc::new(move |path: &str| {
                let _ = &guard;
                format!("T:{path}")
            })),
        )
        .unwrap();
    rows.check(
        "stock_set_translate_func|first",
        format!("{} notified={}", label("k07-item"), released.get()),
    );
    let guard = Released(released.clone());
    stock
        .set_translate_func(
            "k07-dom",
            Some(Rc::new(move |path: &str| {
                let _ = &guard;
                format!("t:{path}")
            })),
        )
        .unwrap();
    rows.check(
        "stock_set_translate_func|replaced",
        format!("{} notified={}", label("k07-heap"), released.get()),
    );
    stock.set_translate_func("k07-dom", None).unwrap();
    rows.check(
        "stock_set_translate_func|cleared",
        format!("{} notified={}", label("k07-item"), released.get()),
    );
    stock
        .add_static(leaked(vec![item("k07-item", Some("_Again"), 0, 0, None)]))
        .unwrap();
    rows.check("stock_add_static|replaced", label("k07-item"));
    stock
        .add_static(leaked(vec![item("k07-nolabel", None, 0, 0, None)]))
        .unwrap();
    rows.check(
        "stock_add_static|null label",
        format!(
            "{} {}",
            stock.lookup("k07-nolabel").is_some(),
            label("k07-nolabel")
        ),
    );
    let ids = stock.list_ids();
    let added = ids
        .iter()
        .filter(|id| *id == "k07-heap" || *id == "k07-item")
        .count();
    rows.check("stock_list_ids|added", added.to_string());
    let original = item(
        "k07-item",
        Some("_K07"),
        GDK_CONTROL_MASK,
        KEY_K,
        Some("k07-dom"),
    );
    let copy = original.copy();
    original.free();
    rows.check(
        "stock_item_copy|original freed",
        format!(
            "{} {} {}",
            copy.stock_id,
            copy.label.as_deref().unwrap_or("null"),
            copy.translation_domain.as_deref().unwrap_or("null")
        ),
    );
    copy.free();

    let sizes = IconSizes::new();
    let big = sizes.register("k07-r06", 40, 30).unwrap();
    sizes.register_alias("k07-r06-alias", big).unwrap();
    let alias = sizes.from_name("k07-r06-alias");
    let looked = sizes.lookup(alias);
    rows.check(
        "icon_size_register_alias|lookup",
        format!(
            "{} {} name={}",
            i32::from(looked.is_some()),
            looked.map_or("-1x-1".to_owned(), |(w, h)| format!("{w}x{h}")),
            sizes.get_name(alias).unwrap_or_else(|| "null".to_owned())
        ),
    );
    let again = sizes
        .register("k07-r06", 50, 20)
        .map_or(IconSize(0), |size| size);
    let (w, h) = sizes.lookup(big).unwrap();
    rows.check(
        "icon_size_register|again",
        format!("same={} {w}x{h}", i32::from(again == big)),
    );
    let settings = |size| match sizes.lookup_for_settings(size) {
        Some((w, h)) => format!("1 {w}x{h}"),
        None => "0 -7x-7".to_owned(),
    };
    rows.check("icon_size_lookup_for_settings|registered", settings(big));
    rows.check(
        "icon_size_lookup_for_settings|unknown",
        settings(UNREGISTERED),
    );
    rows.check(
        "icon_size_lookup|invalid",
        i32::from(sizes.lookup(IconSize::INVALID).is_some()).to_string(),
    );
    rows.check(
        "icon_size_from_name|alias",
        if sizes.from_name("k07-r06-alias") == big {
            "same"
        } else {
            "other"
        },
    );
    sweep.finish();
}
