//! Module: hex_toolkit.tests.verify_smoke.s04.printing
//! Purpose: Smoke PaperSize, PageSetup, PrintSettings, PrintContext, PrintOperation and
//! PrintOperationPreview.
//! Created: 2026-11-16
//! Architecture: Everything runs on in-memory objects; files go only to Cargo's per-target
//! scratch directory. No printer backend is installed, so printing refuses cleanly; export
//! writes a PDF to the scratch directory and the preview is claimed by a handler, so no
//! preview command or CUPS service is started.

use crate::fixture::NameLog;
use hex_toolkit::print_settings::{
    CustomPaperFiles, NumberUpLayout, PageOrientation, PageSetup, PaperDefaults, PaperSize,
    PrintDataError, PrintDuplex, PrintKeyFile, PrintPageRange, PrintPageSet, PrintPages,
    PrintQuality, PrintSettings, PrintUnit, keys,
};
use hex_toolkit::printing::{
    PrintAction, PrintContext, PrintCoordinateUnit, PrintError, PrintOperation, PrintPreviewRender,
    PrintPropertyValue, PrintResult, PrintStatus,
};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

const A4_MM: (f64, f64) = (210.0, 297.0);
const LETTER_INCH: (f64, f64) = (8.5, 11.0);
const DEFAULT_MARGIN_INCH: f64 = 0.25;
const A4_BOTTOM_MARGIN_INCH: f64 = 0.56;
const CUSTOM_MM: (f64, f64) = (100.0, 150.0);
const MARGIN_MM: f64 = 10.0;
const TOLERANCE: f64 = 0.01;
const PAGE_COUNT: i32 = 2;
const MAX_ADVANCES: usize = 64;
const PRINT_DPI: [f64; 2] = [72.0, 72.0];
const HARD_MARGINS_POINTS: [f64; 4] = [1.0, 2.0, 3.0, 4.0];
const SETTINGS_RESOLUTION: i32 = 600;

fn near(left: f64, right: f64) -> bool {
    (left - right).abs() < TOLERANCE
}

fn a4_defaults() -> PaperDefaults {
    PaperDefaults::from_locale(Some("de_DE"), None)
}

/// A fresh path in Cargo's scratch directory for this test binary.
fn scratch_file(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("smoke-s04-printing");
    std::fs::create_dir_all(&directory).expect("scratch directory");
    let path = directory.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

/// Advances until the operation leaves InProgress; the bound keeps a stuck run from hanging.
fn advance_to_end(operation: &PrintOperation) -> Result<PrintResult, PrintError> {
    for _ in 0..MAX_ADVANCES {
        match operation.advance()? {
            PrintResult::InProgress => {}
            result => return Ok(result),
        }
    }
    panic!("print operation did not finish");
}

#[test]
fn paper_size_constructors_dimensions_and_serialization() {
    let a4 = PaperSize::new_with_defaults(None, &a4_defaults());
    assert_eq!(a4.name(), "iso_a4");
    assert_eq!(a4.display_name(), "A4");
    assert!(near(a4.width(PrintUnit::Millimeters), A4_MM.0));
    assert!(near(a4.height(PrintUnit::Millimeters), A4_MM.1));
    assert!(!a4.is_custom() && !a4.is_ipp());
    assert_eq!(
        a4.ppd_name(),
        Some("A4"),
        "standard papers report their PPD name"
    );
    assert!(near(
        a4.default_top_margin(PrintUnit::Inches),
        DEFAULT_MARGIN_INCH
    ));
    assert!(near(
        a4.default_left_margin(PrintUnit::Inches),
        DEFAULT_MARGIN_INCH
    ));
    assert!(near(
        a4.default_right_margin(PrintUnit::Inches),
        DEFAULT_MARGIN_INCH
    ));
    assert!(near(
        a4.default_bottom_margin(PrintUnit::Inches),
        A4_BOTTOM_MARGIN_INCH
    ));
    assert_eq!(
        PaperDefaults::from_locale(Some("en_US.UTF-8"), None).name(),
        "na_letter"
    );
    let letter = PaperSize::new(Some("na_letter"));
    assert!(near(letter.width(PrintUnit::Inches), LETTER_INCH.0));
    assert!(near(letter.height(PrintUnit::Inches), LETTER_INCH.1));
    assert!(!letter.is_equal(&a4));
    assert!(PaperSize::new(Some("iso_a4")).is_equal(&a4));
    let unknown = PaperSize::new(Some("smoke_unknown"));
    assert!(
        near(unknown.width(PrintUnit::Millimeters), A4_MM.0),
        "unknown names are A4 sized"
    );
    assert!(!PaperSize::get_default_current().is_empty());

    let mut custom = PaperSize::new_custom(
        "smoke-custom",
        "Smoke",
        CUSTOM_MM.0,
        CUSTOM_MM.1,
        PrintUnit::Millimeters,
    );
    assert!(custom.is_custom());
    assert_eq!(custom.display_name(), "Smoke");
    custom
        .set_size(CUSTOM_MM.1, CUSTOM_MM.0, PrintUnit::Millimeters)
        .unwrap();
    assert!(near(custom.width(PrintUnit::Millimeters), CUSTOM_MM.1));
    let mut standard = a4.clone();
    assert!(matches!(
        standard.set_size(1.0, 1.0, PrintUnit::Millimeters),
        Err(PrintDataError::NotCustom)
    ));
    assert!(near(
        custom.default_bottom_margin(PrintUnit::Inches),
        DEFAULT_MARGIN_INCH
    ));

    let ppd = PaperSize::new_from_ppd("A4", "A4", 595.0, 842.0);
    assert_eq!(ppd.name(), "iso_a4");
    assert_eq!(ppd.ppd_name(), Some("A4"));
    let ppd_custom = PaperSize::new_from_ppd("Smoke", "Smoke paper", 100.0, 200.0);
    assert!(ppd_custom.is_custom());
    assert!(near(ppd_custom.width(PrintUnit::Points), 100.0));
    let ipp = PaperSize::new_from_ipp("iso_a4_210x297mm", 595.28, 841.89).unwrap();
    assert!(ipp.is_ipp() && !ipp.is_custom());
    let ipp_custom = PaperSize::new_from_ipp("smoke_ipp", 10.0, 20.0).unwrap();
    assert!(ipp_custom.is_custom() && !ipp_custom.is_ipp());

    let mut file = PrintKeyFile::new();
    custom.to_key_file(&mut file, "Paper").unwrap();
    let loaded = PaperSize::new_from_key_file(&file, Some("Paper")).unwrap();
    assert!(loaded.is_equal(&custom));
    assert!(near(loaded.width(PrintUnit::Millimeters), CUSTOM_MM.1));
    assert!(matches!(
        PaperSize::new_from_key_file(&file, Some("Missing")),
        Err(PrintDataError::MissingGroup)
    ));
    let variant = a4.to_gvariant().unwrap();
    let restored = PaperSize::new_from_gvariant(&variant).unwrap();
    assert!(restored.is_equal(&a4));
    assert!(near(restored.height(PrintUnit::Millimeters), A4_MM.1));

    let empty_config = scratch_file("no-config");
    let files = CustomPaperFiles::new(&empty_config, &empty_config);
    let builtin = PaperSize::get_paper_sizes_from_files(true, &files);
    assert!(builtin.iter().any(|paper| paper.name() == "iso_a4"));
    assert_eq!(
        builtin.len(),
        PaperSize::get_paper_sizes_from_files(false, &files).len(),
        "no custom paper files exist"
    );
    drop(custom);
}

#[test]
fn page_setup_defaults_margins_orientation_and_files() {
    let mut setup = PageSetup::new_with_defaults(&a4_defaults());
    assert_eq!(setup.get_orientation(), PageOrientation::Portrait);
    assert_eq!(setup.get_paper_size().name(), "iso_a4");
    assert!(near(
        setup.get_top_margin(PrintUnit::Inches),
        DEFAULT_MARGIN_INCH
    ));
    assert!(near(
        setup.get_bottom_margin(PrintUnit::Inches),
        A4_BOTTOM_MARGIN_INCH
    ));
    assert!(near(
        setup.get_left_margin(PrintUnit::Inches),
        DEFAULT_MARGIN_INCH
    ));
    assert!(near(
        setup.get_right_margin(PrintUnit::Inches),
        DEFAULT_MARGIN_INCH
    ));
    assert!(near(setup.get_paper_width(PrintUnit::Millimeters), A4_MM.0));
    assert!(near(
        setup.get_paper_height(PrintUnit::Millimeters),
        A4_MM.1
    ));
    let horizontal_margins = 2.0 * DEFAULT_MARGIN_INCH * 25.4;
    assert!(near(
        setup.get_page_width(PrintUnit::Millimeters),
        A4_MM.0 - horizontal_margins
    ));

    for (margin, set) in [
        (
            0,
            PageSetup::set_top_margin as fn(&mut PageSetup, f64, PrintUnit),
        ),
        (1, PageSetup::set_bottom_margin),
        (2, PageSetup::set_left_margin),
        (3, PageSetup::set_right_margin),
    ] {
        set(
            &mut setup,
            MARGIN_MM + f64::from(margin),
            PrintUnit::Millimeters,
        );
    }
    assert!(near(
        setup.get_top_margin(PrintUnit::Millimeters),
        MARGIN_MM
    ));
    assert!(near(
        setup.get_bottom_margin(PrintUnit::Millimeters),
        MARGIN_MM + 1.0
    ));
    assert!(near(
        setup.get_left_margin(PrintUnit::Millimeters),
        MARGIN_MM + 2.0
    ));
    assert!(near(
        setup.get_right_margin(PrintUnit::Millimeters),
        MARGIN_MM + 3.0
    ));
    setup.set_orientation(PageOrientation::Landscape);
    assert_eq!(setup.get_orientation(), PageOrientation::Landscape);
    assert!(
        near(setup.get_paper_width(PrintUnit::Millimeters), A4_MM.1),
        "landscape swaps"
    );
    assert!(near(
        setup.get_page_height(PrintUnit::Millimeters),
        A4_MM.0 - (MARGIN_MM + 2.0) - (MARGIN_MM + 3.0)
    ));

    let letter = PaperSize::new(Some("na_letter"));
    let copy = setup.clone();
    setup.set_paper_size(&letter);
    assert_eq!(setup.get_paper_size().name(), "na_letter");
    assert!(
        near(setup.get_top_margin(PrintUnit::Millimeters), MARGIN_MM),
        "margins kept"
    );
    setup.set_paper_size_and_default_margins(&letter);
    assert!(near(
        setup.get_top_margin(PrintUnit::Inches),
        DEFAULT_MARGIN_INCH
    ));
    assert_eq!(
        copy.get_paper_size().name(),
        "iso_a4",
        "a copy is independent"
    );

    let mut file = PrintKeyFile::new();
    copy.to_key_file(&mut file, None).unwrap();
    let loaded = PageSetup::new_from_key_file(&file, None).unwrap();
    assert_eq!(loaded, copy);
    let mut reloaded = PageSetup::new_with_defaults(&a4_defaults());
    reloaded.load_key_file(&file, None).unwrap();
    assert_eq!(reloaded.get_orientation(), PageOrientation::Landscape);
    assert!(matches!(
        reloaded.load_key_file(&PrintKeyFile::new(), None),
        Err(PrintDataError::MissingGroup)
    ));
    assert_eq!(
        PageSetup::new_from_gvariant(&copy.to_gvariant().unwrap()),
        copy
    );

    let path = scratch_file("page-setup.ini");
    copy.to_file(&path).unwrap();
    assert_eq!(PageSetup::new_from_file(&path).unwrap(), copy);
    let mut from_disk = PageSetup::new_with_defaults(&a4_defaults());
    from_disk.load_file(&path).unwrap();
    assert_eq!(from_disk, copy);
    assert!(PageSetup::new_from_file(scratch_file("missing.ini")).is_err());
}

#[test]
fn print_settings_defaults_typed_accessors_and_files() {
    let mut settings = PrintSettings::new();
    assert!(settings.get_printer().is_none());
    assert_eq!(settings.get_n_copies(), 1);
    assert_eq!(settings.get_number_up(), 1);
    assert_eq!(settings.get_resolution(), 300);
    assert_eq!(settings.get_resolution_x(), 300);
    assert_eq!(settings.get_resolution_y(), 300);
    assert_eq!(settings.get_printer_lpi(), 150.0);
    assert_eq!(settings.get_scale(), 100.0);
    assert!(settings.get_use_color() && settings.get_collate() && !settings.get_reverse());
    assert_eq!(settings.get_orientation(), PageOrientation::Portrait);
    assert_eq!(settings.get_duplex(), PrintDuplex::Simplex);
    assert_eq!(settings.get_quality(), PrintQuality::Normal);
    assert_eq!(settings.get_page_set(), PrintPageSet::All);
    assert_eq!(settings.get_print_pages(), PrintPages::All);
    assert_eq!(
        settings.get_number_up_layout(),
        NumberUpLayout::LeftToRightTopToBottom
    );
    assert!(settings.get_paper_size().is_none());
    assert_eq!(settings.get_paper_width(PrintUnit::Millimeters), 0.0);
    assert!(settings.get_page_ranges().is_empty());
    for getter in [
        PrintSettings::get_default_source,
        PrintSettings::get_media_type,
        PrintSettings::get_dither,
        PrintSettings::get_finishings,
        PrintSettings::get_output_bin,
    ] {
        assert!(getter(&settings).is_none());
    }

    settings.set_printer(Some("Smoke Printer"));
    settings.set_default_source(Some("tray-1"));
    settings.set_media_type(Some("stationery"));
    settings.set_dither(Some("fine"));
    settings.set_finishings(Some("staple"));
    settings.set_output_bin(Some("top"));
    settings.set_n_copies(3);
    settings.set_number_up(2);
    settings.set_number_up_layout(NumberUpLayout::TopToBottomLeftToRight);
    settings.set_printer_lpi(75.0);
    settings.set_scale(50.0);
    settings.set_use_color(false);
    settings.set_collate(false);
    settings.set_reverse(true);
    settings.set_orientation(PageOrientation::ReverseLandscape);
    settings.set_duplex(PrintDuplex::Vertical);
    settings.set_quality(PrintQuality::High);
    settings.set_page_set(PrintPageSet::Odd);
    settings.set_print_pages(PrintPages::Ranges);
    settings.set_resolution(SETTINGS_RESOLUTION);
    assert_eq!(settings.get_printer(), Some("Smoke Printer"));
    assert_eq!(settings.get_default_source(), Some("tray-1"));
    assert_eq!(settings.get_media_type(), Some("stationery"));
    assert_eq!(settings.get_dither(), Some("fine"));
    assert_eq!(settings.get_finishings(), Some("staple"));
    assert_eq!(settings.get_output_bin(), Some("top"));
    assert_eq!((settings.get_n_copies(), settings.get_number_up()), (3, 2));
    assert_eq!(
        settings.get_number_up_layout(),
        NumberUpLayout::TopToBottomLeftToRight
    );
    assert_eq!(
        (settings.get_printer_lpi(), settings.get_scale()),
        (75.0, 50.0)
    );
    assert!(!settings.get_use_color() && !settings.get_collate() && settings.get_reverse());
    assert_eq!(
        settings.get_orientation(),
        PageOrientation::ReverseLandscape
    );
    assert_eq!(settings.get_duplex(), PrintDuplex::Vertical);
    assert_eq!(settings.get_quality(), PrintQuality::High);
    assert_eq!(settings.get_page_set(), PrintPageSet::Odd);
    assert_eq!(settings.get_print_pages(), PrintPages::Ranges);
    assert_eq!(settings.get_resolution(), SETTINGS_RESOLUTION);
    settings.set_resolution_xy(SETTINGS_RESOLUTION, SETTINGS_RESOLUTION / 2);
    assert_eq!(settings.get_resolution_y(), SETTINGS_RESOLUTION / 2);
    assert_eq!(
        settings.get_resolution(),
        SETTINGS_RESOLUTION,
        "resolution follows x"
    );

    let ranges = [
        PrintPageRange { start: 0, end: 2 },
        PrintPageRange { start: 4, end: 4 },
    ];
    settings.set_page_ranges(&ranges);
    assert_eq!(settings.get(keys::PAGE_RANGES), Some("0-2,4"));
    assert_eq!(settings.get_page_ranges(), ranges);
    settings.set_paper_size(Some(&PaperSize::new(Some("iso_a4"))));
    assert_eq!(
        settings
            .get_paper_size()
            .map(|paper| paper.name().to_owned())
            .as_deref(),
        Some("iso_a4")
    );
    let custom = PaperSize::new_custom("smoke", "Smoke", 10.0, 20.0, PrintUnit::Millimeters);
    settings.set_paper_size(Some(&custom));
    assert!(near(
        settings.get_paper_height(PrintUnit::Millimeters),
        20.0
    ));
    assert!(
        settings
            .get_paper_size()
            .is_some_and(|paper| paper.is_custom())
    );
    settings.set_paper_width(1.0, PrintUnit::Inches);
    assert!(near(settings.get_paper_width(PrintUnit::Millimeters), 25.4));

    settings.set("smoke-key", Some("value"));
    assert!(settings.has_key("smoke-key"));
    settings.set_int("smoke-int", -7);
    settings.set_double("smoke-double", 1.5);
    settings.set_bool("smoke-bool", true);
    settings.set_length("smoke-length", 2.0, PrintUnit::Inches);
    assert_eq!(settings.get_int("smoke-int"), -7);
    assert_eq!(settings.get_int_with_default("absent", 9), 9);
    assert_eq!(settings.get_double("smoke-double"), 1.5);
    assert_eq!(settings.get_double_with_default("absent", 2.5), 2.5);
    assert!(settings.get_bool("smoke-bool") && !settings.get_bool("absent"));
    assert!(near(
        settings.get_length("smoke-length", PrintUnit::Millimeters),
        50.8
    ));
    settings.set("smoke-int", Some("12abc"));
    assert_eq!(
        settings.get_int("smoke-int"),
        12,
        "a numeric prefix is read"
    );
    let mut seen = 0;
    settings.foreach(|_, _| seen += 1);
    assert!(seen > 10);
    assert!(settings.unset("smoke-key") && !settings.unset("smoke-key"));
    settings.set("smoke-int", None);
    assert!(!settings.has_key("smoke-int"));

    let copy = settings.clone();
    assert_eq!(copy, settings);
    let mut file = PrintKeyFile::new();
    settings.to_key_file(&mut file, None).unwrap();
    assert_eq!(
        PrintSettings::new_from_key_file(&file, None).unwrap(),
        settings
    );
    let mut loaded = PrintSettings::new();
    loaded.load_key_file(&file, None).unwrap();
    assert_eq!(loaded, settings);
    assert_eq!(
        PrintSettings::new_from_gvariant(&settings.to_gvariant()),
        settings
    );
    let path = scratch_file("print-settings.ini");
    settings.to_file(&path).unwrap();
    assert_eq!(PrintSettings::new_from_file(&path).unwrap(), settings);
    let mut from_disk = PrintSettings::new();
    from_disk.load_file(&path).unwrap();
    assert_eq!(from_disk, settings);
    assert!(PrintSettings::new_from_file(scratch_file("absent.ini")).is_err());
}

#[test]
fn print_context_dimensions_margins_and_text() {
    let setup = PageSetup::new_with_defaults(&a4_defaults());
    let context = PrintContext::new(
        setup.clone(),
        PrintCoordinateUnit::Points,
        false,
        PRINT_DPI,
        Some(HARD_MARGINS_POINTS),
    )
    .unwrap();
    assert_eq!(context.get_page_setup(), setup);
    assert_eq!(
        (context.get_dpi_x(), context.get_dpi_y()),
        (PRINT_DPI[0], PRINT_DPI[1])
    );
    assert!(near(
        context.get_width(),
        setup.get_page_width(PrintUnit::Points)
    ));
    assert!(near(
        context.get_height(),
        setup.get_page_height(PrintUnit::Points)
    ));
    let margins = context.get_hard_margins().unwrap();
    for (got, expected) in margins.iter().zip(HARD_MARGINS_POINTS) {
        assert!(near(*got, expected));
    }
    assert!(context.get_cairo_context().is_none());
    assert!(context.get_pango_fontmap().is_none());
    let _layout = context.create_pango_layout();
    let _pango = context.create_pango_context();

    let full = PrintContext::new(
        setup.clone(),
        PrintCoordinateUnit::Millimeters,
        true,
        PRINT_DPI,
        None,
    )
    .unwrap();
    assert!(near(full.get_width(), A4_MM.0), "full page in millimeters");
    assert!(full.get_hard_margins().is_none());
    assert!(
        PrintContext::new(
            setup.clone(),
            PrintCoordinateUnit::Points,
            false,
            [0.0, 72.0],
            None
        )
        .is_err()
    );
    assert!(
        PrintContext::new(
            setup,
            PrintCoordinateUnit::Points,
            false,
            PRINT_DPI,
            Some([-1.0, 0.0, 0.0, 0.0])
        )
        .is_err()
    );
}

#[test]
fn print_operation_properties_refusal_and_export() {
    let operation = PrintOperation::new();
    assert_eq!(operation.get_status(), PrintStatus::Initial);
    assert_eq!(
        operation.get_status_string(),
        "",
        "GTK's status-string starts empty"
    );
    assert!(!operation.is_finished());
    assert!(operation.get_error().is_none());
    assert!(operation.get_default_page_setup().is_none());
    assert!(operation.get_print_settings().is_none());
    assert!(!operation.get_embed_page_setup());
    assert!(!operation.get_has_selection() && !operation.get_support_selection());
    assert_eq!(operation.get_n_pages_to_print(), -1);
    let properties = operation.properties();
    assert!(!properties.allow_async && !properties.show_progress);
    assert!(!properties.track_print_status && !properties.use_full_page);
    assert_eq!((properties.current_page, properties.n_pages), (-1, -1));
    assert_eq!(properties.unit, PrintCoordinateUnit::Pixels);
    assert!(properties.export_filename.is_none() && properties.custom_tab_label.is_none());
    assert_eq!(operation.custom_tab_label_text(), "Application");

    let log = NameLog::default();
    let sink = log.clone();
    operation.connect_notify(move |change| sink.push(change.name));
    for _ in 0..2 {
        operation.set_allow_async(true).unwrap();
        operation.set_embed_page_setup(true).unwrap();
        operation.set_has_selection(true).unwrap();
        operation.set_support_selection(true).unwrap();
        operation.set_show_progress(true).unwrap();
        operation.set_track_print_status(true).unwrap();
        operation.set_use_full_page(true).unwrap();
        operation.set_unit(PrintCoordinateUnit::Points).unwrap();
        operation.set_n_pages(PAGE_COUNT).unwrap();
        operation.set_current_page(1).unwrap();
    }
    for name in [
        "allow-async",
        "embed-page-setup",
        "has-selection",
        "support-selection",
        "show-progress",
        "track-print-status",
        "use-full-page",
        "unit",
        "n-pages",
        "current-page",
    ] {
        assert_eq!(log.count(name), 1, "{name}");
    }
    for _ in 0..2 {
        operation.set_job_name("Smoke job".to_owned()).unwrap();
        operation
            .set_custom_tab_label(Some("Tab".to_owned()))
            .unwrap();
    }
    assert_eq!(
        log.count("job-name"),
        1,
        "the typed setter notifies job-name only on change"
    );
    assert_eq!(log.count("custom-tab-label"), 2);
    assert_eq!(operation.custom_tab_label_text(), "Tab");
    operation.set_default_page_setup(None).unwrap();
    assert_eq!(
        log.count("default-page-setup"),
        0,
        "None over None is unchanged"
    );
    operation
        .set_default_page_setup(Some(PageSetup::new_with_defaults(&a4_defaults())))
        .unwrap();
    operation
        .set_print_settings(Some(PrintSettings::new()))
        .unwrap();
    assert!(operation.get_default_page_setup().is_some());
    assert!(operation.get_print_settings().is_some());
    assert_eq!(log.count("default-page-setup"), 1);
    assert!(matches!(
        operation.set_n_pages(0),
        Err(PrintError::InvalidValue)
    ));
    assert!(matches!(
        operation.set_current_page(PAGE_COUNT),
        Err(PrintError::InvalidValue)
    ));
    assert!(matches!(
        operation.set_property("job-name", PrintPropertyValue::Bool(true)),
        Err(PrintError::InvalidValue)
    ));
    assert!(matches!(
        operation.property("job-name"),
        Some(PrintPropertyValue::Text(Some(name))) if name == "Smoke job"
    ));
    assert!(operation.property("missing").is_none());

    assert!(matches!(
        operation.begin(PrintAction::Print),
        Err(PrintError::Unsupported("printer backend"))
    ));
    assert!(matches!(
        operation.begin(PrintAction::PrintDialog),
        Err(PrintError::Unsupported("printer backend"))
    ));
    assert_eq!(
        operation.get_status(),
        PrintStatus::Initial,
        "a refusal changes nothing"
    );

    let pages = Rc::new(RefCell::new(Vec::new()));
    let sink = pages.clone();
    operation.connect_draw_page(move |event| sink.borrow_mut().push(event.page));
    let begun = Rc::new(Cell::new(0));
    let counter = begun.clone();
    operation.connect_begin_print(move |_| counter.set(counter.get() + 1));
    let finished = Rc::new(RefCell::new(None));
    let sink = finished.clone();
    operation.connect_done(move |event| *sink.borrow_mut() = Some(event.result));
    let path = scratch_file("export.pdf");
    operation
        .set_export_filename(Some(path.to_string_lossy().into_owned()))
        .unwrap();
    operation.set_allow_async(false).unwrap();
    operation.set_show_progress(false).unwrap();
    operation.set_track_print_status(false).unwrap();
    operation.begin(PrintAction::Export).unwrap();
    assert_eq!(operation.get_status(), PrintStatus::Preparing);
    assert_eq!(advance_to_end(&operation).unwrap(), PrintResult::Apply);
    assert_eq!(*pages.borrow(), [0, 1]);
    assert_eq!(begun.get(), 1);
    assert_eq!(*finished.borrow(), Some(PrintResult::Apply));
    assert!(
        !operation.is_finished(),
        "a GTK export ends without a finished status"
    );
    assert_eq!(operation.get_status(), PrintStatus::GeneratingData);
    assert_eq!(operation.get_n_pages_to_print(), PAGE_COUNT);
    let written = std::fs::read(&path).unwrap();
    assert!(written.starts_with(b"%PDF"), "export writes a PDF");
    assert_eq!(operation.pdf_bytes().unwrap(), written);
    assert!(matches!(
        operation.set_defer_drawing(),
        Err(PrintError::WrongPhase)
    ));
    assert!(matches!(
        operation.draw_page_finish(),
        Err(PrintError::WrongPhase)
    ));
    operation.cancel();
    assert_eq!(
        operation.get_status(),
        PrintStatus::GeneratingData,
        "cancel after done is a no-op"
    );
    operation.set_n_pages(PAGE_COUNT + 1).unwrap();
    assert_eq!(
        operation.properties().n_pages,
        PAGE_COUNT + 1,
        "GTK accepts property writes after the run"
    );

    let cancelled = PrintOperation::new();
    cancelled.set_n_pages(1).unwrap();
    cancelled
        .set_export_filename(Some(
            scratch_file("cancelled.pdf").to_string_lossy().into_owned(),
        ))
        .unwrap();
    cancelled.begin(PrintAction::Export).unwrap();
    cancelled.cancel();
    assert_eq!(advance_to_end(&cancelled).unwrap(), PrintResult::Cancel);
    assert_eq!(cancelled.get_status(), PrintStatus::FinishedAborted);
}

#[test]
fn print_operation_preview_claimed_by_handler() {
    let operation = PrintOperation::new();
    operation.set_n_pages(PAGE_COUNT).unwrap();
    let preview = operation.preview();
    assert!(
        matches!(preview.context(), Err(PrintError::WrongPhase)),
        "inactive preview"
    );
    let claimed = Rc::new(Cell::new(0));
    let counter = claimed.clone();
    operation.connect_preview(move |_| {
        counter.set(counter.get() + 1);
        true
    });
    let ready = Rc::new(Cell::new(0));
    let counter = ready.clone();
    preview.connect_ready(move |_| counter.set(counter.get() + 1));
    operation.begin(PrintAction::Preview).unwrap();
    for _ in 0..MAX_ADVANCES {
        operation.advance().unwrap();
        if ready.get() > 0 {
            break;
        }
    }
    assert_eq!(claimed.get(), 1, "the handler claims the preview");
    assert_eq!(ready.get(), 1, "ready is emitted once");
    assert!(preview.context().is_ok());
    assert!(preview.is_selected(0).unwrap());
    assert!(!preview.is_selected(PAGE_COUNT).unwrap());
    let rendered = preview.render_page(1).unwrap();
    assert!(matches!(rendered, PrintPreviewRender::Rendered(ref page) if page.page == 1));
    assert!(matches!(
        preview.render_page(PAGE_COUNT),
        Err(PrintError::InvalidValue)
    ));
    preview.end_preview().unwrap();
    preview.end_preview().unwrap();
    assert!(matches!(
        preview.render_page(0),
        Err(PrintError::WrongPhase)
    ));
    let weak = preview.downgrade();
    drop(preview);
    assert!(
        weak.upgrade().is_some(),
        "the operation keeps its preview alive"
    );
}
