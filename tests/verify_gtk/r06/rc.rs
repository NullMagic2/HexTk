//! Module: hex_toolkit.tests.verify_gtk.r06.rc
//! Purpose: Check gtk_rc_* and GtkRcStyle copies against GTK 3.24: theme/engine/IM paths with
//! no, fixture and empty overrides, module and pixmap lookups, default files, parse/reparse/
//! reset no-ops, styles by class path and per label phase, copies outliving their source.
//! Created: 2026-11-28
//! Architecture: probes/rc.out (V/probes/gtk2-r06/rc.c), path rows from a fresh process per
//! environment. HexTk takes the installation (/usr, its libdir, 3.0.0, host "linux" as the
//! probe printed) and environment explicitly (RcPaths); HOME is the probe fixture's home.

use crate::gtk_r06_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::legacy_style::{
    RcInstallation, RcPathEnvironment, RcPaths, RcStyle, RcStyleData, rc_add_default_file,
    rc_find_module_in_path, rc_find_pixmap_in_path, rc_get_default_files, rc_get_im_module_file,
    rc_get_im_module_path, rc_get_module_dir, rc_get_style, rc_get_style_by_paths,
    rc_get_theme_dir, rc_parse, rc_parse_string, rc_reparse_all, rc_reparse_all_for_settings,
    rc_reset_styles, rc_set_default_files,
};
use hex_toolkit::settings::SettingsRegistry;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::WidgetPathTypes;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

const TABLE: &str = include_str!("probes/rc.out");
const HOME: &str = "/home/x/.cache/hextk-verify/fixtures/r06/home";
/// Deliberate difference (terminal destroy): gtk_rc_get_style of a destroyed label refuses in
/// HexTk (no style is made for a destroyed widget); GTK still answers its style.
const DESTROYED_STYLE: &str = "rc_get_style|destroyed";

fn installation() -> RcInstallation {
    RcInstallation {
        library_directory: PathBuf::from("/usr/lib/x86_64-linux-gnu"),
        data_prefix: PathBuf::from("/usr"),
        binary_version: OsString::from("3.0.0"),
        host: OsString::from("linux"),
        module_suffix: OsString::from("so"),
        home_directory: PathBuf::from(HOME),
        im_module_file: None,
    }
}

fn environment(step: &str) -> RcPathEnvironment {
    match step {
        "plain" => RcPathEnvironment::default(),
        "env" => RcPathEnvironment {
            gtk_path: Some(OsString::from("/k07/a: ~/k07b :~")),
            gtk_exe_prefix: Some(PathBuf::from("/k07/exe")),
            gtk_data_prefix: Some(PathBuf::from("/k07/data")),
            gtk_im_module_file: Some(PathBuf::from("/k07/im.cache")),
        },
        "empty" => RcPathEnvironment {
            gtk_path: Some(OsString::new()),
            gtk_data_prefix: Some(PathBuf::new()),
            ..RcPathEnvironment::default()
        },
        _ => unreachable!("unknown environment {step}"),
    }
}

fn shown(path: Option<PathBuf>) -> String {
    path.map_or("null".to_owned(), |path| path.display().to_string())
}

fn screen() -> GdkScreen {
    let display = GdkDisplay::new(":gtk2-r06-rc").unwrap();
    GdkScreen::new(&display, 0, ":gtk2-r06-rc.0").unwrap()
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
fn rc_paths_follow_each_environment_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let registry = SettingsRegistry::new();
    let settings = registry.get_for_screen(&screen()).unwrap();
    let mut sweep = Sweep::new("rc paths");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    for step in ["plain", "env", "empty"] {
        rows.check(&format!("home|{step}"), HOME);
        let paths = RcPaths::new(installation(), environment(step));
        rows.check(
            &format!("rc_get_theme_dir|{step}"),
            rc_get_theme_dir(&paths).display().to_string(),
        );
        rows.check(
            &format!("rc_get_module_dir|{step}"),
            rc_get_module_dir(&paths).display().to_string(),
        );
        rows.check(
            &format!("rc_get_im_module_path|{step}"),
            rc_get_im_module_path(&paths).map_or("error".to_owned(), |path| {
                path.to_string_lossy().into_owned()
            }),
        );
        rows.check(
            &format!("rc_get_im_module_file|{step}"),
            rc_get_im_module_file(&paths).display().to_string(),
        );
        rows.check(
            &format!("rc_find_module_in_path|{step} missing"),
            shown(rc_find_module_in_path(&paths, Path::new("k07-missing")).unwrap()),
        );
        rows.check(
            &format!("rc_find_module_in_path|{step} absolute"),
            shown(rc_find_module_in_path(&paths, Path::new("/k07/abs/libk07.so")).unwrap()),
        );
        rows.check(
            &format!("rc_find_pixmap_in_path|{step}"),
            shown(rc_find_pixmap_in_path(&settings, Path::new("k07.png")).filename),
        );
    }
    sweep.finish();
}

fn files() -> String {
    let files = rc_get_default_files().unwrap_or_default();
    let names: Vec<String> = files
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    format!("[{}]", names.join(","))
}

#[test]
fn rc_files_parsers_styles_and_copies_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let registry = SettingsRegistry::new();
    let settings = registry.get_for_screen(&screen()).unwrap();
    let mut sweep = Sweep::new("rc entry points");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    rows.check("rc_get_default_files|initial", files());
    rc_set_default_files(&[PathBuf::from("/k07/a.rc"), PathBuf::from("/k07/b.rc")]);
    rows.check("rc_set_default_files|after", files());
    rc_add_default_file(Path::new("/k07/c.rc"));
    rows.check("rc_add_default_file|after", files());
    rc_add_default_file(Path::new(""));
    rows.check("rc_add_default_file|empty", files());
    rc_set_default_files(&[]);
    rows.check("rc_set_default_files|empty list", files());
    rc_parse(Path::new("/k07/missing.rc"));
    rows.check("rc_parse|missing file", "ok");
    rc_parse_string("");
    rc_parse_string("style \"k07\" { bg[NORMAL] = \"#ff0000\" } widget_class \"*\" style \"k07\"");
    rows.check("rc_parse_string|style", "ok");
    rows.check("rc_reparse_all|after parse", rc_reparse_all().to_string());
    rows.check(
        "rc_reparse_all_for_settings|force",
        rc_reparse_all_for_settings(&settings, true).to_string(),
    );
    rows.check(
        "rc_reparse_all_for_settings|lazy",
        rc_reparse_all_for_settings(&settings, false).to_string(),
    );
    let environment = StyleEnvironment::new();
    rows.check(
        "rc_reset_styles|default",
        if rc_reset_styles(&environment, &settings).is_ok() {
            "ok"
        } else {
            "error"
        },
    );
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    types.register("GtkWindow", Some(&widget)).unwrap();
    let label = types.register("GtkLabel", Some(&widget)).unwrap();
    for (step, widget_path, class_path, type_) in [
        ("class path", None, Some("GtkWindow.GtkLabel"), None),
        ("no class path", Some("k07"), None, Some(&label)),
        ("empty class path", None, Some(""), Some(&label)),
        ("nothing", None, None, None),
    ] {
        let style = rc_get_style_by_paths(
            &settings,
            Some(&environment),
            &types,
            widget_path,
            class_path,
            type_,
        );
        let got = match style {
            Ok(style) => {
                let path = style.get_context().and_then(|context| context.get_path());
                let path = match path {
                    Some(path) if path.length() > 0 => format!(
                        "{} {}",
                        path.length(),
                        path.get_object_type()
                            .map_or("-".to_owned(), |type_| type_.name().to_owned())
                    ),
                    _ => "null".to_owned(),
                };
                format!("style path={path}")
            }
            Err(_) => "null path=null".to_owned(),
        };
        rows.check(&format!("rc_get_style_by_paths|{step}"), got);
    }
    for phase in Phase::ALL {
        let label = Label::new("k07");
        let owned = OwnedWidget::new(label.clone());
        let _placed = scene.place(&owned, phase);
        let got = match rc_get_style(&label.widget()) {
            Ok(style) => format!("style context={}", style.has_context()),
            Err(_) => "null context=false".to_owned(),
        };
        let key = format!("rc_get_style|{}", phase.label());
        if key == DESTROYED_STYLE {
            rows.sweep
                .check(&key, "refused", got, "null context=false".to_owned());
            continue;
        }
        rows.check(&key, got);
    }
    let rc = RcStyle::new();
    rc.set_data(RcStyleData {
        name: Some("k07".to_owned()),
        x_thickness: 4,
        ..RcStyleData::default()
    })
    .unwrap();
    let copy = rc.copy().unwrap();
    drop(rc);
    let data = copy.data();
    rows.check(
        "rc_style_copy|original released",
        format!(
            "name={} xthickness={} ythickness={}",
            data.name.as_deref().unwrap_or("null"),
            data.x_thickness,
            data.y_thickness
        ),
    );
    let again = copy.copy().unwrap().data();
    rows.check(
        "rc_style_copy|copy of copy",
        format!(
            "name={} xthickness={}",
            again.name.as_deref().unwrap_or("null"),
            again.x_thickness
        ),
    );
    sweep.finish();
}
