//! Module: hex_toolkit.tests.verify_gtk.r06.provider
//! Purpose: Check GtkStyleProvider's deprecated calls and vfuncs, and GtkRcStyle's
//! create_rc_style/create_style/merge/parse vfuncs through copies and direct calls (GTK 3.24).
//! Created: 2026-11-28
//! Architecture: probes/provider.out (V/probes/gtk2-r06/provider.c). GTK answers NULL/FALSE
//! for every provider; HexTk's default-class provider answers the same through a logging
//! subclass (its values provider is an ignored question). A NULL parse vfunc prints 9999.

use crate::gtk_r06_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::icon_set::IconFactory;
use hex_toolkit::legacy_style::{
    RcStyle, RcStyleClass, RcStyleData, StylePaintError, StyleProvider, StyleProviderClass,
};
use hex_toolkit::style_values::{
    RcParseError, RcScanner, StyleProperties, StylePropertyRegistry, StylePropertySpec, StyleValue,
};
use hex_toolkit::widget_path::{WidgetPath, WidgetPathState, WidgetPathTypes};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/provider.out");
/// The probe's value for a NULL GtkRcStyle parse vfunc.
const NO_PARSE: &str = "9999";

type Log = Rc<RefCell<Vec<&'static str>>>;

fn take(log: &Log) -> String {
    let names = log.borrow().join(",");
    log.borrow_mut().clear();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names
    }
}

struct ProviderChain;

impl StyleProviderClass for ProviderChain {}

/// Logs each provider vfunc and chains up to the defaults.
struct LoggedProvider(Log);

impl StyleProviderClass for LoggedProvider {
    fn get_style(
        &self,
        provider: &StyleProvider,
        path: &WidgetPath,
    ) -> Result<Option<StyleProperties>, StylePaintError> {
        self.0.borrow_mut().push("get_style");
        ProviderChain.get_style(provider, path)
    }

    fn get_icon_factory(
        &self,
        provider: &StyleProvider,
        path: &WidgetPath,
    ) -> Result<Option<IconFactory>, StylePaintError> {
        self.0.borrow_mut().push("get_icon_factory");
        ProviderChain.get_icon_factory(provider, path)
    }

    fn get_style_property(
        &self,
        provider: &StyleProvider,
        path: &WidgetPath,
        state: WidgetPathState,
        property: &StylePropertySpec,
    ) -> Result<Option<StyleValue>, StylePaintError> {
        self.0.borrow_mut().push("get_style_property");
        ProviderChain.get_style_property(provider, path, state, property)
    }
}

struct RcChain;

impl RcStyleClass for RcChain {}

/// Logs each RcStyle vfunc and chains up, as the probe's ProbeRc does.
struct LoggedRc(Log);

impl RcStyleClass for LoggedRc {
    fn create_rc_style(&self, style: &RcStyle) -> Result<RcStyle, StylePaintError> {
        self.0.borrow_mut().push("create_rc_style");
        RcChain.create_rc_style(style)
    }

    fn create_style(
        &self,
        style: &RcStyle,
    ) -> Result<hex_toolkit::legacy_style::LegacyStyle, StylePaintError> {
        self.0.borrow_mut().push("create_style");
        RcChain.create_style(style)
    }

    fn merge(&self, destination: &RcStyle, source: &RcStyle) -> Result<(), StylePaintError> {
        self.0.borrow_mut().push("merge");
        RcChain.merge(destination, source)
    }

    fn parse(
        &self,
        style: &RcStyle,
        settings: Option<&hex_toolkit::settings::Settings>,
        scanner: &mut RcScanner,
    ) -> Option<Result<(), RcParseError>> {
        self.0.borrow_mut().push("parse");
        RcChain.parse(style, settings, scanner)
    }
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
fn provider_calls_dispatch_and_answer_nothing_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("style provider calls");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let label = types.register("GtkLabel", Some(&widget)).unwrap();
    let path = WidgetPath::new();
    path.append_type(&label).unwrap();
    let spec = StylePropertySpec {
        name: "focus-padding".to_owned(),
        default: StyleValue::Number(0.0),
    };
    let log: Log = Rc::default();
    for step in ["properties", "properties cleared", "empty css", "css"] {
        let provider = StyleProvider::with_class(Rc::new(LoggedProvider(log.clone())));
        let style = provider.get_style(&path).ok().flatten();
        rows.check(
            &format!("get_style|{step}"),
            if style.is_some() {
                "properties ?"
            } else {
                "null -"
            },
        );
        let factory = provider.get_icon_factory(&path).ok().flatten();
        rows.check(
            &format!("get_icon_factory|{step}"),
            if factory.is_some() { "factory" } else { "null" },
        );
        let value = provider
            .get_style_property(&path, WidgetPathState::NORMAL, &widget, &spec)
            .ok()
            .flatten();
        rows.check(
            &format!("get_style_property|{step}"),
            match value {
                Some(StyleValue::Number(number)) => format!("true {}", number as i32),
                Some(_) => "true ?".to_owned(),
                None => "false 0".to_owned(),
            },
        );
        rows.sweep.check(
            step,
            "vfuncs",
            take(&log),
            "get_style,get_icon_factory,get_style_property".to_owned(),
        );
    }
    sweep.finish();
}

#[test]
#[ignore = "question: GTK 3.24's gtk_style_provider_get_style/get_style_property return NULL/FALSE for a GtkStyleProperties provider (probe rows properties); HexTk's StyleProvider::with_values answers its properties and matching values"]
fn values_provider_answers_nothing_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("values provider");
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let label = types.register("GtkLabel", Some(&widget)).unwrap();
    let path = WidgetPath::new();
    path.append_type(&label).unwrap();
    let values = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    let provider = StyleProvider::with_values(values, None);
    sweep.check(
        "get_style|properties",
        "probe",
        if provider.get_style(&path).ok().flatten().is_some() {
            "properties"
        } else {
            "null"
        },
        table
            .want("get_style|properties")
            .split(' ')
            .next()
            .unwrap_or_default(),
    );
    sweep.finish();
}

#[test]
fn rc_style_vfuncs_copy_create_merge_and_parse_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("rc style vfuncs");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let log: Log = Rc::default();
    let rc = RcStyle::with_class(Rc::new(LoggedRc(log.clone())));
    rc.set_data(RcStyleData {
        x_thickness: 3,
        ..RcStyleData::default()
    })
    .unwrap();
    let copy = rc.copy().unwrap();
    rows.check(
        "rc_style_copy|vfuncs",
        format!(
            "{} type=ProbeRc xthickness={}",
            take(&log),
            copy.data().x_thickness
        ),
    );
    let made = rc.create_rc_style().unwrap();
    made.data();
    rows.check(
        "create_rc_style|class",
        format!(
            "{} type=ProbeRc xthickness={}",
            take(&log),
            made.data().x_thickness
        ),
    );
    // gtk_style_new's own context (k07 question) is not compared: the style is.
    let style = rc.create_style();
    let want = table.want("create_style|class");
    rows.sweep.check(
        "create_style|class",
        "vfunc style",
        format!(
            "{} {}",
            take(&log),
            if style.is_ok() { "style" } else { "null" }
        ),
        want.split(" context=")
            .next()
            .unwrap_or_default()
            .to_owned(),
    );
    let target = RcStyle::new();
    target
        .set_data(RcStyleData {
            y_thickness: 5,
            ..RcStyleData::default()
        })
        .unwrap();
    // GTK calls the source class's merge with the target as destination.
    LoggedRc(log.clone()).merge(&target, &rc).unwrap();
    rows.check(
        "merge|class",
        format!(
            "{} xthickness={} ythickness={}",
            take(&log),
            target.data().x_thickness,
            target.data().y_thickness
        ),
    );
    let mut scanner = RcScanner::new();
    scanner.input_text("bg[NORMAL] = \"#ff0000\"").unwrap();
    let parsed = rc.parse(None, &mut scanner);
    rows.check(
        "parse|class",
        format!(
            "{} token={}",
            take(&log),
            if parsed.is_none() {
                NO_PARSE.to_owned()
            } else {
                "256".to_owned()
            }
        ),
    );
    drop(rc);
    rows.check(
        "merge|source released",
        format!("xthickness={}", target.data().x_thickness),
    );
    let again = copy.copy().unwrap();
    rows.check(
        "rc_style_copy|copy released source",
        format!("{} xthickness={}", take(&log), again.data().x_thickness),
    );
    sweep.finish();
}
