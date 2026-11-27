//! Module: hex_toolkit.tests.verify_gtk.k02.about
//! Purpose: Sweep the GtkAboutDialog properties, getters and setters through every dialog
//! phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each row places a fresh about dialog in a phase, reads the default, sets a
//! value, sets it again and clears it, recording the value and notify names of each step
//! (probes/about_props.out from V/probes/gtk-k02/about_props.c, which names the application
//! "verify_gtk" like the Rust defaults below).

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::{place_window, text};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::about_dialog::{AboutDefaults, AboutDialog, AboutLicense};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use std::sync::Arc;

const TABLE: &str = include_str!("probes/about_props.out");
const KEY_FIELDS: usize = 3;
const PROGRAM: &str = "verify_gtk";
const LOGO_SIDE: u32 = 16;
const PEOPLE: [&str; 2] = ["A1", "A2"];
/// Rows GTK 3.24.52 cannot print: clearing logo-icon-name segfaults it on a destroyed dialog.
const GTK_CRASH_ROWS: [(Phase, &str, &str); 1] = [(Phase::Destroyed, "logo-icon-name", "null")];
/// Destroyed-dialog rows under HexTk's terminal-destroy rule: the destroyed window refuses
/// the title write that program-name makes, so only program-name is notified.
const DESTROYED_ROWS: [(&str, &str, &str); 2] = [
    ("program-name", "set", "P1|[program-name]"),
    ("program-name", "null", "verify_gtk|[program-name]"),
];
const CLEAR: RgbaPixel = RgbaPixel {
    red: 0,
    green: 0,
    blue: 0,
    alpha: 0,
};

fn logo() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(LOGO_SIDE, LOGO_SIDE).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, CLEAR).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn people(list: Option<Arc<[Arc<str>]>>) -> String {
    list.map_or("null".to_owned(), |list| {
        let names: Vec<&str> = list.iter().map(|name| &**name).collect();
        format!("[{}]", names.join(","))
    })
}

fn license_nick(license: AboutLicense) -> String {
    match license {
        AboutLicense::Unknown => "unknown",
        AboutLicense::Custom => "custom",
        AboutLicense::Mit => "mit-x11",
        _ => "other",
    }
    .to_owned()
}

struct Ctx<'a> {
    about: &'a AboutDialog,
    logo: &'a Arc<ImagePixels>,
}

type Get = fn(&Ctx) -> String;
/// The step: false sets the value, true clears it.
type Set = fn(&Ctx, bool);

macro_rules! text_prop {
    ($name:literal, $get:ident, $set:ident, $value:literal) => {
        (
            $name,
            (|c| text(c.about.$get())) as Get,
            (|c, clear| {
                let _ = c.about.$set(if clear { None } else { Some($value) });
            }) as Set,
        )
    };
}

macro_rules! people_prop {
    ($name:literal, $get:ident, $set:ident) => {
        (
            $name,
            (|c| people(c.about.$get())) as Get,
            (|c, clear| {
                let _ = c.about.$set(if clear { None } else { Some(&PEOPLE[..]) });
            }) as Set,
        )
    };
}

fn props() -> Vec<(&'static str, Get, Set)> {
    vec![
        text_prop!("program-name", get_program_name, set_program_name, "P1"),
        text_prop!("version", get_version, set_version, "1.0"),
        text_prop!("copyright", get_copyright, set_copyright, "C"),
        text_prop!("comments", get_comments, set_comments, "Cm"),
        text_prop!("license", get_license, set_license, "L"),
        text_prop!("website", get_website, set_website, "http://a.test"),
        text_prop!("website-label", get_website_label, set_website_label, "W"),
        text_prop!(
            "translator-credits",
            get_translator_credits,
            set_translator_credits,
            "T"
        ),
        people_prop!("authors", get_authors, set_authors),
        people_prop!("documenters", get_documenters, set_documenters),
        people_prop!("artists", get_artists, set_artists),
        (
            "logo",
            |c| match c.about.get_logo() {
                None => "null".to_owned(),
                Some(logo) if Arc::ptr_eq(&logo, c.logo) => "logo".to_owned(),
                Some(_) => "other".to_owned(),
            },
            |c, clear| {
                let _ = c.about.set_logo((!clear).then(|| c.logo.clone()));
            },
        ),
        text_prop!(
            "logo-icon-name",
            get_logo_icon_name,
            set_logo_icon_name,
            "edit-copy"
        ),
        (
            "license-type",
            |c| license_nick(c.about.get_license_type()),
            |c, clear| {
                let license = if clear {
                    AboutLicense::Unknown
                } else {
                    AboutLicense::Mit
                };
                let _ = c.about.set_license_type(license);
            },
        ),
        (
            "wrap-license",
            |c| c.about.get_wrap_license().to_string(),
            |c, clear| {
                let _ = c.about.set_wrap_license(!clear);
            },
        ),
    ]
}

fn sweep_about(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = scene.runtime().window_environment();
        let logo = logo();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, get, set) in props().into_iter().filter(|(n, _, _)| names.contains(n)) {
                let defaults = AboutDefaults {
                    program_name: Some(Arc::from(PROGRAM)),
                    logo: None,
                    program: None,
                };
                let about = AboutDialog::new_with_environment(defaults, None, &environment)
                    .expect("the about dialog builds");
                place_window(&scene, &about.window(), phase);
                let ctx = Ctx {
                    about: &about,
                    logo: &logo,
                };
                let notes = Notes::watch(&about.widget());
                let mut rows = vec![("default", format!("{}|[]", get(&ctx)))];
                for (step, clear) in [("set", false), ("same", false), ("null", true)] {
                    set(&ctx, clear);
                    rows.push((step, format!("{}|{}", get(&ctx), notes.take())));
                }
                for (step, got) in rows {
                    if GTK_CRASH_ROWS.contains(&(phase, name, step)) {
                        continue;
                    }
                    let mut want = table.want(&format!("{}|{name}|{step}", phase.label()));
                    if phase == Phase::Destroyed {
                        if let Some((_, _, row)) = DESTROYED_ROWS
                            .iter()
                            .find(|(member, when, _)| *member == name && *when == step)
                        {
                            want = row;
                        }
                    }
                    sweep.check(&format!("{name} {step}"), phase.label(), got.as_str(), want);
                }
                about.window().widget().destroy();
            }
        }
        sweep.finish();
    });
}

#[test]
fn about_program_text_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_about(
        "about program text",
        &["program-name", "version", "copyright", "comments"],
    );
}

#[test]
fn about_website_and_translator_properties_round_trip_and_notify_like_gtk() {
    sweep_about(
        "about website and translators",
        &["website", "website-label", "translator-credits"],
    );
}

#[test]
fn about_credit_lists_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_about("about credit lists", &["authors", "documenters", "artists"]);
}

#[test]
fn about_license_properties_round_trip_and_notify_like_gtk() {
    sweep_about(
        "about license",
        &["license", "license-type", "wrap-license"],
    );
}

#[test]
fn about_logo_properties_round_trip_and_notify_like_gtk() {
    sweep_about("about logo", &["logo", "logo-icon-name"]);
}
