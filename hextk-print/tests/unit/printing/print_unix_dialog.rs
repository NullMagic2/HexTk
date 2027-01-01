use super::*;
use crate::print_settings::PageOrientation;

fn editor() -> PrintUnixDialog {
    let queues = parse_queues(
        "A accepting requests since Monday\nB accepting requests since Tuesday\nC not accepting requests\nsystem default destination: B\n",
    );
    assert_eq!(queues.len(), 2);
    PrintUnixDialog::with_printers(None, None, queues).unwrap()
}

fn enabled(d: &PrintUnixDialog, response: ResponseId) -> bool {
    d.dialog()
        .get_widget_for_response(response)
        .unwrap()
        .widget_state()
        .is_sensitive()
}

#[test]
fn queue_selection_and_job_settings_round_trip() {
    let d = editor();
    assert_eq!(d.get_selected_printer().unwrap().name, "B");
    let mut s = PrintSettings::new();
    s.set_printer(Some("A"));
    s.set("vendor-option", Some("fine"));
    s.set_n_copies(3);
    s.set_collate(true);
    s.set_reverse(true);
    s.set_scale(87.5);
    s.set_number_up(4);
    s.set_page_set(PrintPageSet::Odd);
    s.set_duplex(PrintDuplex::Vertical);
    s.set_print_pages(PrintPages::Ranges);
    s.set_page_ranges(&[
        PrintPageRange { start: 0, end: 2 },
        PrintPageRange { start: 7, end: 7 },
    ]);
    d.set_settings(Some(&s)).unwrap();
    assert_eq!(d.0.ranges.get_text().unwrap(), "1-3, 8");
    let result = d.get_settings().unwrap();
    assert_eq!(result.get_printer(), Some("A"));
    assert_eq!(result.get_page_ranges(), s.get_page_ranges());
    assert_eq!(result.get_n_copies(), 3);
    assert!(result.get_reverse() && result.get_collate());
    assert_eq!(result.get_scale(), 87.5);
    assert_eq!(result.get_number_up(), 4);
    assert_eq!(result.get_page_set(), PrintPageSet::Odd);
    assert_eq!(result.get_duplex(), PrintDuplex::Vertical);
    assert_eq!(result.get("vendor-option"), Some("fine"));
    d.select_printer("B").unwrap();
    assert_eq!(s.get_printer(), Some("A"));
}

#[test]
fn invalid_ranges_and_unavailable_printers_block_print() {
    let d = editor();
    d.select_mode(PrintPages::Ranges).unwrap();
    for bad in ["", "0", "5-2", "1,", "1-x", "2147483648"] {
        d.0.ranges.set_text(bad).unwrap();
        assert!(d.get_settings().is_err());
        assert!(!enabled(&d, ResponseId::OK));
    }
    d.0.ranges.set_text("2-4, 7").unwrap();
    assert!(enabled(&d, ResponseId::OK));
    let mut s = PrintSettings::new();
    s.set_printer(Some("missing"));
    d.set_settings(Some(&s)).unwrap();
    assert!(d.get_selected_printer().is_none());
    assert!(!enabled(&d, ResponseId::OK));
    d.select_printer("B").unwrap();
    assert!(enabled(&d, ResponseId::OK));
    let empty = PrintUnixDialog::with_printers(None, None, vec![]).unwrap();
    assert!(!enabled(&empty, ResponseId::OK));
    assert!(!enabled(&empty, ResponseId::APPLY));
    empty
        .set_manual_capabilities(PrintCapabilities::PREVIEW)
        .unwrap();
    assert!(enabled(&empty, ResponseId::APPLY));
    assert!(!enabled(&empty, ResponseId::OK));
}

#[test]
fn page_selection_tracks_document_state() {
    let d = editor();
    d.set_current_page(0).unwrap();
    d.select_mode(PrintPages::Current).unwrap();
    assert_eq!(d.mode(), PrintPages::Current);
    d.set_current_page(-1).unwrap();
    assert_eq!(d.mode(), PrintPages::All);
    d.set_has_selection(true).unwrap();
    d.set_support_selection(true).unwrap();
    d.select_mode(PrintPages::Selection).unwrap();
    assert_eq!(d.mode(), PrintPages::Selection);
    d.set_has_selection(false).unwrap();
    assert_eq!(d.mode(), PrintPages::All);
}

#[test]
fn embedded_setup_and_custom_tab_are_real_children() {
    let d = editor();
    assert!(!d.get_page_setup_set());
    assert!(!d.0.paper_grid.widget().is_visible());
    d.set_embed_page_setup(true).unwrap();
    assert!(d.0.paper_grid.widget().is_visible());
    let mut setup = PageSetup::new();
    setup.set_orientation(PageOrientation::Landscape);
    setup.set_paper_size(&PaperSize::new(Some("iso_a3")));
    d.set_page_setup(&setup).unwrap();
    assert!(d.get_page_setup_set());
    let s = d.get_settings().unwrap();
    assert_eq!(s.get_orientation(), PageOrientation::Landscape);
    assert_eq!(s.get_paper_size().unwrap().name(), "iso_a3");
    d.add_custom_tab(
        &OwnedWidget::new(CheckButton::new_with_label("Headers")),
        &OwnedWidget::new(Label::new("Document")),
    )
    .unwrap();
    assert_eq!(d.0.tabs.n_pages(), 3);
}
