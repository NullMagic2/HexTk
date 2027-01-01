use super::*;

#[test]
fn file_patterns_visibility_and_selection_stay_in_sync() {
    let chooser = FileChooserWidget::new(
        FileChooserAction::Open,
        MainContext::new(),
        FilterMimeDatabase::new(),
    ).unwrap().chooser();
    assert!(!chooser.get_select_multiple());
    chooser.set_select_multiple(true).unwrap();
    let items = ["lib.rs", "Cargo.toml", "LICENSE", ".secret.rs", ".config", "src"];
    chooser.0.state.borrow_mut().files = items.iter().map(|name| {
        FileChooserFile::from_observation(
            FileLocation::from_path(&std::env::temp_dir().join(name)).unwrap(),
            name,
            matches!(*name, ".config" | "src"),
            name.starts_with('.'),
            None,
        )
    }).collect();
    let all = chooser.add_pattern_filter("All files", "*.*").unwrap();
    let source = chooser.add_pattern_filter("Source", "*.rs; *.toml").unwrap();
    assert!(chooser.add_pattern_filter("Empty", "; ").is_err());
    chooser.select_all().unwrap();
    assert_eq!(chooser.get_filenames().unwrap().len(), 3);
    chooser.set_filter(Some(&source)).unwrap();
    assert_eq!(chooser.get_filenames().unwrap().len(), 2);
    chooser.0.show_hidden.set_active(true).unwrap();
    assert!(chooser.0.menu.hidden.is_active());
    assert_eq!(chooser.visible_files().unwrap().len(), 5);
    chooser.select_all().unwrap();
    assert_eq!(chooser.get_filenames().unwrap().len(), 3);
    chooser.set_show_hidden(false).unwrap();
    assert_eq!(chooser.get_filenames().unwrap().len(), 2);
    chooser.set_filter(Some(&all)).unwrap();
    chooser.set_action(FileChooserAction::SelectFolder).unwrap();
    assert_eq!(chooser.visible_files().unwrap().len(), 1);
    chooser.set_show_hidden(true).unwrap();
    assert_eq!(chooser.visible_files().unwrap().len(), 2);
    chooser.set_action(FileChooserAction::Save).unwrap();
    assert_eq!(chooser.tree_view().get_selection().get_mode(), selection_mode(false));
    assert!(chooser.set_select_multiple(true).is_err());
}

#[test]
fn location_click_selects_the_full_path_and_reselect_preserves_edits() {
    let widget = FileChooserWidget::new(FileChooserAction::Open, MainContext::new(), FilterMimeDatabase::new()).unwrap();
    let chooser = widget.chooser();
    let folder = std::env::temp_dir().join("Café notes");
    chooser.0.state.borrow_mut().folder = Some(FileLocation::from_path(&folder).unwrap());
    let entry = widget.location_entry();
    chooser.0.path.clicked().unwrap();
    assert!(entry.widget().is_visible());
    assert_eq!(entry.get_text().unwrap(), folder.to_str().unwrap());
    let selected = entry.editable().get_selection_bounds().bounds;
    assert_eq!((selected.start, selected.end), (0, entry.editable().length()));
    entry.set_text("New folder").unwrap();
    chooser.location_popup(None).unwrap();
    assert_eq!(entry.get_text().unwrap(), "New folder");
    let selected = entry.editable().get_selection_bounds().bounds;
    assert_eq!((selected.start, selected.end), (0, 10));
    chooser.0.cancel_location.clicked().unwrap();
    assert!(!entry.widget().is_visible());
    chooser.0.path.clicked().unwrap();
    assert_eq!(entry.get_text().unwrap(), folder.to_str().unwrap());
    assert_eq!(widget.get_current_folder(), Some(folder));
}

#[test]
fn mapping_loads_home_once_unless_navigation_is_already_pending() {
    for action in [FileChooserAction::Open, FileChooserAction::SelectFolder] {
        let desktop = DesktopPlaces { home: Some(std::env::temp_dir()), ..Default::default() };
        let dialog = FileChooserDialog::with_desktop(
            Some("Choose"),
            None,
            action,
            MainContext::new(),
            FilterMimeDatabase::new(),
            &NATIVE_BUTTONS,
            FileChooserDesktopSettings::with_places(desktop),
        ).unwrap();
        let chooser = dialog.chooser();
        let widget = dialog.chooser_widget().widget();
        assert!(chooser.0.state.borrow().pending.is_none());
        widget.set_mapped(true).unwrap();
        let first = chooser.0.state.borrow().pending.unwrap();
        widget.set_mapped(false).unwrap();
        widget.set_mapped(true).unwrap();
        assert_eq!(chooser.0.state.borrow().pending, Some(first));
        chooser.set_current_folder(&std::env::current_dir().unwrap()).unwrap();
        let explicit = chooser.0.state.borrow().pending.unwrap();
        assert_ne!(first, explicit);
        widget.set_mapped(false).unwrap();
        widget.set_mapped(true).unwrap();
        assert_eq!(chooser.0.state.borrow().pending, Some(explicit));
        dialog.window().widget().destroy();
    }
}

#[test]
fn back_then_reload_preserves_forward_and_a_new_visit_branches() {
    let mut history = FolderHistory::default();
    let [root, a, b] = ["/", "/a", "/b"].map(|path| FileLocation::from_path(Path::new(path)).unwrap());
    history.visit(&root);
    history.visit(&a);
    history.requested = Some(0);
    history.visit(&root);
    history.visit(&root);
    assert_eq!(history.current, 0);
    assert_eq!(history.folders[1], a);
    history.visit(&b);
    assert_eq!(history.folders, [root, b]);
    assert_eq!(history.current, 1);
}
