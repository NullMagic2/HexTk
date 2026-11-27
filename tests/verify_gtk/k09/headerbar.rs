//! Module: hex_toolkit.tests.verify_gtk.k09.headerbar
//! Purpose: Sweep GtkHeaderBar members, child properties, properties, guarded inputs and its
//! constructor in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/headerbar.out (V/probes/gtk-k09/headerbar.c). Each row
//! builds a fresh header bar holding a (packed start) and b (packed end), places it in the
//! phase and logs notify and child-notify names. GTK's disposed header bar keeps taking writes;
//! terminal destroy refuses them (named rows below).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Log, destroyed_or, refused};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, public_kids, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::header_bar::{HeaderBar, HeaderBarChildId, HeaderBarPack};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{HeaderBarProperty, HeaderBarPropertyValue};
use std::sync::Arc;

const TABLE: &str = include_str!("probes/headerbar.out");
const PROPS: [&str; 8] = [
    "title",
    "subtitle",
    "has-subtitle",
    "custom-title",
    "show-close-button",
    "decoration-layout",
    "decoration-layout-set",
    "spacing",
];
const DESTROYED: &str = "null null 1 null 0 null 0 6 | - ||[]";
/// GTK's disposed header bar keeps taking writes and children; terminal destroy refuses them.
const DESTROYED_ROWS: [(&str, &str); 11] = [
    ("set_title", DESTROYED),
    ("set_title null", DESTROYED),
    ("set_subtitle", DESTROYED),
    ("set_has_subtitle", DESTROYED),
    ("set_custom_title", DESTROYED),
    (
        "set_custom_title null",
        "null null 1 null 0 null 0 6 | - | orphan|[]",
    ),
    ("set_show_close_button", DESTROYED),
    ("set_decoration_layout", DESTROYED),
    ("set_decoration_layout null", DESTROYED),
    ("pack_start", DESTROYED),
    ("pack_end", DESTROYED),
];
/// GTK adopts a packed child as the custom title too (after warning "Can't set a parent on
/// widget which has a parent"); HexTk refuses the double admission. The later row follows.
const MISUSE_ROWS: [(&str, &str); 2] = [
    (
        "set_custom_title packed child",
        " null 1 null 0  1 6 | a,b | a:0,0 b:1,1|[]",
    ),
    ("spacing -4", " null 1 null 0  1 6 | a,b | a:0,0 b:1,1|[]"),
];

struct Subject {
    bar: HeaderBar,
    ids: [HeaderBarChildId; 2],
    c: OwnedWidget,
    d: OwnedWidget,
    owned: OwnedWidget,
}

impl Subject {
    fn make(log: &Log) -> Self {
        let bar = HeaderBar::new().unwrap();
        let ids = [
            bar.pack_start(&kid("a", log)).unwrap(),
            bar.pack_end(&kid("b", log)).unwrap(),
        ];
        let owned = OwnedWidget::new(bar.clone());
        Self {
            bar,
            ids,
            c: kid("c", log),
            d: kid("d", log),
            owned,
        }
    }
}

fn text(value: Option<Arc<str>>) -> String {
    value.map_or_else(|| "null".to_owned(), |v| v.to_string())
}

/// Pack type and position of the named children; the position child property counts the
/// user's side children only (the title controls are internal).
fn packs(bar: &HeaderBar) -> String {
    let snapshot = bar.snapshot();
    let side: Vec<_> = snapshot
        .children
        .iter()
        .filter(|c| matches!(c.body.widget.get_name().as_ref(), "a" | "b" | "d"))
        .collect();
    let mut out = String::new();
    for name in ["a", "b", "d"] {
        let Some((pos, child)) = side
            .iter()
            .enumerate()
            .find(|(_, c)| c.body.widget.get_name().as_ref() == name)
        else {
            continue;
        };
        let pack = i32::from(child.pack == HeaderBarPack::End);
        out.push_str(&format!(" {name}:{pack},{pos}"));
    }
    out
}

fn state(bar: &HeaderBar) -> String {
    format!(
        "{} {} {} {} {} {} {} {} | {} |{}",
        text(bar.title()),
        text(bar.subtitle()),
        b01(bar.has_subtitle()),
        wname(bar.custom_title().map(|c| c.widget_state()).as_ref()),
        b01(bar.show_close_button()),
        text(bar.decoration_layout()),
        b01(bar.decoration_layout_set()),
        bar.spacing(),
        public_kids(&bar.widget()),
        packs(bar)
    )
}

type Member = fn(&Subject, &Log) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_title", |s, _| {
            let _ = s.bar.set_title(Some("T"));
            let _ = s.bar.set_title(Some("T"));
            state(&s.bar)
        }),
        ("set_title null", |s, log| {
            let _ = s.bar.set_title(Some("T"));
            log.take();
            let _ = s.bar.set_title(None);
            state(&s.bar)
        }),
        ("set_subtitle", |s, _| {
            let _ = s.bar.set_subtitle(Some("S"));
            let _ = s.bar.set_subtitle(Some("S"));
            state(&s.bar)
        }),
        ("set_has_subtitle", |s, _| {
            let _ = s.bar.set_has_subtitle(false);
            let _ = s.bar.set_has_subtitle(false);
            state(&s.bar)
        }),
        ("set_custom_title", |s, _| {
            let _ = s.bar.set_custom_title(Some(&s.c));
            let _ = s.bar.set_custom_title(Some(&s.c));
            state(&s.bar)
        }),
        ("set_custom_title null", |s, log| {
            let _ = s.bar.set_custom_title(Some(&s.c));
            log.take();
            let _ = s.bar.set_custom_title(None);
            let parent = s.c.widget_state().container_parent();
            format!(
                "{} {}",
                state(&s.bar),
                if parent.is_some() {
                    "parented"
                } else {
                    "orphan"
                }
            )
        }),
        ("set_show_close_button", |s, _| {
            s.bar.set_show_close_button(true);
            s.bar.set_show_close_button(true);
            state(&s.bar)
        }),
        ("set_decoration_layout", |s, _| {
            s.bar.set_decoration_layout(Some("menu:close"));
            s.bar.set_decoration_layout(Some("menu:close"));
            state(&s.bar)
        }),
        ("set_decoration_layout null", |s, log| {
            s.bar.set_decoration_layout(Some("menu:close"));
            log.take();
            s.bar.set_decoration_layout(None);
            state(&s.bar)
        }),
        ("pack_start", |s, _| {
            let _ = s.bar.pack_start(&s.d);
            state(&s.bar)
        }),
        ("pack_end", |s, _| {
            let _ = s.bar.pack_end(&s.d);
            state(&s.bar)
        }),
        ("child pack-type", |s, _| {
            let _ = s.bar.set_child_pack(s.ids[0], HeaderBarPack::End);
            let _ = s.bar.set_child_pack(s.ids[0], HeaderBarPack::End);
            state(&s.bar)
        }),
        ("child position", |s, _| {
            let _ = s.bar.reorder_child(s.ids[1], 0);
            state(&s.bar)
        }),
        ("remove", |s, _| {
            let _ = s.bar.remove(s.ids[0]);
            state(&s.bar)
        }),
        ("getters", |s, _| state(&s.bar)),
    ]
}

#[test]
fn header_bar_members_and_child_packing_act_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("header bar members");
        for phase in Phase::ALL {
            for (name, run) in members() {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                watch(&s.bar.widget(), &PROPS, &log);
                log.take();
                let got = format!("{}|{}", run(&s, &log), log.take());
                let gtk = table.want(&format!("hb.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, name, gtk)
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn show(bar: &HeaderBar, name: &str) -> String {
    match name {
        "title" => text(bar.title()),
        "subtitle" => text(bar.subtitle()),
        "has-subtitle" => bar.has_subtitle().to_string(),
        "show-close-button" => bar.show_close_button().to_string(),
        "decoration-layout" => text(bar.decoration_layout()),
        "decoration-layout-set" => bar.decoration_layout_set().to_string(),
        _ => bar.spacing().to_string(),
    }
}

fn write(bar: &HeaderBar, name: &str) {
    use HeaderBarProperty as P;
    use HeaderBarPropertyValue as V;
    let (property, value) = match name {
        "title" => (P::Title, V::Text(Some(Arc::from("P")))),
        "subtitle" => (P::Subtitle, V::Text(Some(Arc::from("Q")))),
        "has-subtitle" => (P::HasSubtitle, V::Bool(false)),
        "show-close-button" => (P::ShowCloseButton, V::Bool(true)),
        "decoration-layout" => (P::DecorationLayout, V::Text(Some(Arc::from("close:")))),
        "decoration-layout-set" => (P::DecorationLayoutSet, V::Bool(true)),
        _ => (P::Spacing, V::Spacing(2)),
    };
    let _ = bar.set_property(property, value);
}

#[test]
fn header_bar_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("header bar properties");
        let props = [
            "title",
            "subtitle",
            "has-subtitle",
            "show-close-button",
            "decoration-layout",
            "decoration-layout-set",
            "spacing",
        ];
        for phase in Phase::ALL {
            for name in props {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                watch(&s.bar.widget(), &PROPS, &log);
                log.take();
                let default = show(&s.bar, name);
                write(&s.bar, name);
                let first = log.take();
                write(&s.bar, name);
                let got = format!("{default}|{}|{first}|{}", show(&s.bar, name), log.take());
                let gtk = table.want(&format!("hb.{}|prop:{name}", phase.label()));
                let refused = refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn header_bar_inputs_at_their_limits_and_constructor_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("header bar limits");
        let log = Log::default();
        let s = Subject::make(&log);
        watch(&s.bar.widget(), &PROPS, &log);
        log.take();
        let mut row = |name: &str, got: String| {
            let gtk = table.want(&format!("boundary|{name}"));
            let want = destroyed_or(&MISUSE_ROWS, name, gtk);
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let _ = s.bar.set_title(Some(""));
        row(
            "set_title empty",
            format!("{}|{}", state(&s.bar), log.take()),
        );
        s.bar.set_decoration_layout(Some(""));
        row(
            "set_decoration_layout empty",
            format!("{}|{}", state(&s.bar), log.take()),
        );
        let a = s.bar.snapshot().children[0].body.object.clone();
        assert!(
            s.bar.set_custom_title(Some(&a)).is_err(),
            "a packed child cannot be the title"
        );
        row(
            "set_custom_title packed child",
            format!("{}|{}", state(&s.bar), log.take()),
        );
        // GTK's spacing property rejects -4 (out of range); HexTk's type cannot express it.
        row("spacing -4", format!("{}|{}", state(&s.bar), log.take()));
        let fresh = HeaderBar::new().unwrap();
        let _f = OwnedWidget::new(fresh.clone());
        sweep.check(
            "new",
            "ctor",
            state(&fresh).as_str(),
            table.want("ctor|new"),
        );
        sweep.finish();
    });
}
