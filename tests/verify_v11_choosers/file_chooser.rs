//! Module: hex_toolkit.tests.verify_v11_choosers.file_chooser
//! Purpose: Verify FileChooser folder discovery, ordering, filters, selection and properties.
//! Created: 2026-11-13
//! Architecture: Folders are real scratch directories read by the chooser worker threads; the
//! MainContext is pumped with a deadline until the listing lands.

use super::common::{fixture_dir, on_app_stack, pump_until, settle, test_mime, write};
use hex_toolkit::MainContext;
use hex_toolkit::column_store::{ColumnIter, ColumnValue};
use hex_toolkit::file_chooser::{
    FileChooser, FileChooserAction, FileChooserDesktopSettings, FileChooserError,
    FileChooserProperty, FileChooserPropertyValue, FileChooserWidget, FileLocation,
};
use hex_toolkit::file_filter::FileFilter;
use hex_toolkit::places_sidebar::DesktopPlaces;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

const NAME_COLUMN: usize = 0;

/// A folder with two files, a C source, a hidden file and a subfolder.
pub fn sample_folder(name: &str) -> PathBuf {
    let dir = fixture_dir(name);
    write(&dir.join("b.txt"), "bee");
    write(&dir.join("a.png"), "png");
    write(&dir.join("Zeta.c"), "int main;");
    write(&dir.join(".hidden.txt"), "secret");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    write(&dir.join("sub/inner.txt"), "inner");
    dir
}

/// Explicit places (no home, mounts or bookmarks): a chooser never discovers the process mount
/// table, so no test touches the user's mounted drives.
pub fn new_chooser(action: FileChooserAction) -> (MainContext, FileChooser) {
    let context = MainContext::new();
    let desktop = FileChooserDesktopSettings::with_places(DesktopPlaces::default());
    let widget =
        FileChooserWidget::with_desktop(action, context.clone(), test_mime(), desktop).unwrap();
    (context, widget.chooser())
}

/// Starts a folder change and pumps until the chooser shows that folder.
pub fn load_folder(context: &MainContext, chooser: &FileChooser, folder: &Path) {
    chooser.set_current_folder(folder).unwrap();
    let expected = FileLocation::from_path(folder).unwrap();
    assert!(
        pump_until(context, || chooser.get_current_folder_file().as_ref()
            == Some(&expected)),
        "folder {folder:?} did not load"
    );
    settle(context);
}

/// Names in the TreeView model, in displayed order.
pub fn row_names(chooser: &FileChooser) -> Vec<String> {
    let model = chooser.tree_view().get_model().expect("file list model");
    let mut names = Vec::new();
    let mut iter = ColumnIter::invalid();
    let mut valid = model.get_iter_first(&mut iter).unwrap();
    while valid {
        if let ColumnValue::String(Some(name)) = model.get_value(&iter, NAME_COLUMN).unwrap() {
            names.push(name);
        }
        valid = model.iter_next(&mut iter).unwrap();
    }
    names
}

fn visible_names(chooser: &FileChooser) -> Vec<String> {
    let mut names: Vec<String> = chooser
        .visible_files()
        .unwrap()
        .iter()
        .map(|file| file.display_name().to_owned())
        .collect();
    names.sort();
    names
}

fn location(path: &Path) -> FileLocation {
    FileLocation::from_path(path).unwrap()
}

mod v11_file_chooser_core {
    use super::*;

    #[test]
    fn defaults_match_gtk() {
        on_app_stack(|| {
            let (_context, chooser) = new_chooser(FileChooserAction::Open);
            assert_eq!(chooser.get_action(), FileChooserAction::Open);
            assert!(!chooser.get_select_multiple());
            assert!(!chooser.get_show_hidden());
            assert!(chooser.get_local_only());
            assert!(chooser.get_create_folders());
            assert!(!chooser.get_do_overwrite_confirmation());
            assert!(chooser.get_preview_widget_active());
            assert!(chooser.get_use_preview_label());
            assert!(chooser.get_filter().is_none());
            assert!(chooser.list_filters().is_empty());
            assert!(chooser.get_preview_widget().is_none());
            assert!(chooser.get_extra_widget().is_none());
            assert!(chooser.get_preview_file().is_none());
            assert!(chooser.get_preview_filename().is_none());
            assert!(chooser.get_preview_uri().is_none());
            assert!(chooser.list_shortcut_folders().is_empty());
            assert!(chooser.list_shortcut_folder_uris().is_empty());
            assert!(chooser.get_files().unwrap().is_empty());
            assert_eq!(chooser.get_filename().unwrap(), None);
            assert_eq!(chooser.get_uri().unwrap(), None);
            assert!(chooser.get_filenames().unwrap().is_empty());
            assert!(chooser.get_uris().unwrap().is_empty());
            assert_eq!(chooser.get_file().unwrap(), None);
            assert!(!chooser.get_search_mode());
        });
    }

    #[test]
    fn boolean_properties_round_trip_and_notify_every_write() {
        on_app_stack(|| {
            let (_context, chooser) = new_chooser(FileChooserAction::Open);
            let seen = Rc::new(RefCell::new(Vec::new()));
            let sink = seen.clone();
            chooser.connect_property_notify(move |event| sink.borrow_mut().push(event.property));
            chooser.set_select_multiple(true).unwrap();
            chooser.set_select_multiple(true).unwrap();
            chooser.set_show_hidden(true).unwrap();
            chooser.set_local_only(false).unwrap();
            chooser.set_create_folders(false).unwrap();
            chooser.set_do_overwrite_confirmation(true).unwrap();
            chooser.set_preview_widget_active(false).unwrap();
            chooser.set_use_preview_label(false).unwrap();
            assert!(chooser.get_select_multiple());
            assert!(chooser.get_show_hidden());
            assert!(!chooser.get_local_only());
            assert!(!chooser.get_create_folders());
            assert!(chooser.get_do_overwrite_confirmation());
            assert!(!chooser.get_preview_widget_active());
            assert!(!chooser.get_use_preview_label());
            let seen = seen.borrow();
            for property in [
                FileChooserProperty::SelectMultiple,
                FileChooserProperty::ShowHidden,
                FileChooserProperty::LocalOnly,
                FileChooserProperty::CreateFolders,
                FileChooserProperty::DoOverwriteConfirmation,
                FileChooserProperty::PreviewWidgetActive,
                FileChooserProperty::UsePreviewLabel,
            ] {
                // GTK setters are g_object_set: a repeated select-multiple write notifies again.
                let want = if property == FileChooserProperty::SelectMultiple {
                    2
                } else {
                    1
                };
                let count = seen.iter().filter(|seen| **seen == property).count();
                assert_eq!(count, want, "{property:?} notified {count} times");
            }
        });
    }

    #[test]
    fn generic_property_interface_round_trips() {
        on_app_stack(|| {
            let (_context, chooser) = new_chooser(FileChooserAction::Open);
            chooser
                .set_property(FileChooserPropertyValue::ShowHidden(true))
                .unwrap();
            assert!(matches!(
                chooser.property(FileChooserProperty::ShowHidden),
                FileChooserPropertyValue::ShowHidden(true)
            ));
            chooser
                .set_property(FileChooserPropertyValue::Action(FileChooserAction::Save))
                .unwrap();
            assert!(matches!(
                chooser.property(FileChooserProperty::Action),
                FileChooserPropertyValue::Action(FileChooserAction::Save)
            ));
            let filter = FileFilter::new();
            filter.set_name(Some("Text"));
            filter.add_pattern("*.txt");
            chooser
                .set_property(FileChooserPropertyValue::Filter(Some(filter.clone())))
                .unwrap();
            match chooser.property(FileChooserProperty::Filter) {
                FileChooserPropertyValue::Filter(Some(value)) => {
                    assert!(value.same_filter(&filter))
                }
                _ => panic!("filter property lost"),
            }
            for property in [
                FileChooserProperty::CreateFolders,
                FileChooserProperty::DoOverwriteConfirmation,
                FileChooserProperty::LocalOnly,
                FileChooserProperty::PreviewWidgetActive,
                FileChooserProperty::SelectMultiple,
                FileChooserProperty::UsePreviewLabel,
                FileChooserProperty::ExtraWidget,
                FileChooserProperty::PreviewWidget,
            ] {
                let value = chooser.property(property);
                chooser.set_property(value).unwrap();
            }
        });
    }

    #[test]
    fn action_change_resets_selection_and_multiple() {
        on_app_stack(|| {
            let dir = sample_folder("fc-action");
            let (context, chooser) = new_chooser(FileChooserAction::Open);
            load_folder(&context, &chooser, &dir);
            chooser.set_select_multiple(true).unwrap();
            chooser.select_filename(&dir.join("b.txt")).unwrap();
            assert_eq!(chooser.get_filenames().unwrap(), vec![dir.join("b.txt")]);
            let seen = Rc::new(RefCell::new(Vec::new()));
            let sink = seen.clone();
            chooser.connect_property_notify(move |event| sink.borrow_mut().push(event.property));
            chooser.set_action(FileChooserAction::Save).unwrap();
            assert_eq!(chooser.get_action(), FileChooserAction::Save);
            assert!(
                !chooser.get_select_multiple(),
                "saving forbids multiple selection"
            );
            assert_eq!(
                *seen.borrow(),
                vec![
                    FileChooserProperty::Action,
                    FileChooserProperty::SelectMultiple
                ]
            );
            assert!(chooser.get_filenames().unwrap().is_empty());
            assert!(matches!(
                chooser.set_select_multiple(true),
                Err(FileChooserError::WrongAction)
            ));
            seen.borrow_mut().clear();
            chooser.set_action(FileChooserAction::Save).unwrap();
            // GTK's set_action is g_object_set: the same action notifies again (gtk-k11 fc.c).
            assert_eq!(
                *seen.borrow(),
                vec![FileChooserProperty::Action],
                "same action notifies"
            );
        });
    }

    #[test]
    fn current_name_needs_a_saving_action() {
        on_app_stack(|| {
            let (_context, chooser) = new_chooser(FileChooserAction::Open);
            assert!(matches!(
                chooser.get_current_name(),
                Err(FileChooserError::WrongAction)
            ));
            assert!(matches!(
                chooser.set_current_name("x.txt"),
                Err(FileChooserError::WrongAction)
            ));
            chooser.set_action(FileChooserAction::Save).unwrap();
            assert_eq!(chooser.get_current_name().unwrap(), "");
            chooser.set_current_name("report.txt").unwrap();
            assert_eq!(chooser.get_current_name().unwrap(), "report.txt");
            assert_eq!(chooser.name_entry().get_text().unwrap(), "report.txt");
            chooser.set_current_name("").unwrap();
            assert_eq!(chooser.get_current_name().unwrap(), "");
            chooser.set_action(FileChooserAction::CreateFolder).unwrap();
            chooser.set_current_name("New Folder").unwrap();
            assert_eq!(chooser.get_current_name().unwrap(), "New Folder");
        });
    }

    #[test]
    fn locations_reject_relative_remote_and_malformed_input() {
        on_app_stack(|| {
            let (_context, chooser) = new_chooser(FileChooserAction::Open);
            assert!(matches!(
                chooser.set_current_folder(Path::new("relative/dir")),
                Err(FileChooserError::RelativePath)
            ));
            assert!(matches!(
                chooser.set_current_folder_uri("sftp://host/dir"),
                Err(FileChooserError::RemoteUnsupported)
            ));
            assert!(matches!(
                chooser.select_uri("file:///tmp/a?b"),
                Err(FileChooserError::InvalidUri)
            ));
            assert!(chooser.select_filename(Path::new("x")).is_err());
            assert!(chooser.unselect_filename(Path::new("x")).is_err());
            assert!(chooser.unselect_uri("http://x/").is_err());
            assert!(chooser.set_uri("not a uri").is_err());
            assert!(chooser.set_filename(Path::new("")).is_err());
            let spaced = FileLocation::from_path(Path::new("/tmp/a b/ü.txt")).unwrap();
            assert_eq!(spaced.uri(), "file:///tmp/a%20b/%C3%BC.txt");
            let parsed = FileLocation::from_uri("file://localhost/tmp/a%20b").unwrap();
            assert_eq!(parsed.path(), Path::new("/tmp/a b"));
            assert_eq!(chooser.get_current_folder(), None);
            assert_eq!(chooser.get_current_folder_uri(), None);
        });
    }
}

mod v11_file_chooser_folders {
    use super::*;

    #[test]
    fn folder_listing_discovers_and_orders_rows() {
        on_app_stack(|| {
            let dir = sample_folder("fc-listing");
            let (context, chooser) = new_chooser(FileChooserAction::Open);
            let changed = Rc::new(RefCell::new(Vec::new()));
            let sink = changed.clone();
            chooser.connect_current_folder_changed(move |folder| {
                sink.borrow_mut().push(folder.clone())
            });
            load_folder(&context, &chooser, &dir);
            assert_eq!(chooser.get_current_folder(), Some(dir.clone()));
            assert_eq!(
                chooser.get_current_folder_uri(),
                Some(location(&dir).uri().to_owned())
            );
            assert_eq!(*changed.borrow(), vec![location(&dir)]);
            assert_eq!(row_names(&chooser), vec!["a.png", "b.txt", "sub", "Zeta.c"]);
            let files = chooser.visible_files().unwrap();
            let png = files
                .iter()
                .find(|file| file.display_name() == "a.png")
                .unwrap();
            assert_eq!(png.mime_type(), Some("image/png"));
            assert_eq!(png.size(), Some(3));
            assert!(!png.is_directory());
            let sub = files
                .iter()
                .find(|file| file.display_name() == "sub")
                .unwrap();
            assert!(sub.is_directory());
            chooser.set_show_hidden(true).unwrap();
            assert_eq!(
                row_names(&chooser),
                vec![".hidden.txt", "a.png", "b.txt", "sub", "Zeta.c"]
            );
            assert!(
                chooser
                    .visible_files()
                    .unwrap()
                    .iter()
                    .any(|file| file.is_hidden())
            );
        });
    }

    #[test]
    fn newer_folder_request_supersedes_older_listing() {
        on_app_stack(|| {
            let first = sample_folder("fc-first");
            let second = sample_folder("fc-second");
            let (context, chooser) = new_chooser(FileChooserAction::Open);
            let stale = chooser.observe_folder(&location(&first)).unwrap();
            load_folder(&context, &chooser, &second);
            let listing = context
                .wait_future(stale, super::super::common::PUMP_TIMEOUT)
                .unwrap()
                .unwrap();
            assert_eq!(listing.folder(), &location(&first));
            assert!(matches!(
                chooser.apply_listing(listing),
                Err(FileChooserError::Stale)
            ));
            assert_eq!(chooser.get_current_folder(), Some(second.clone()));
            let fresh = chooser.observe_folder(&location(&first)).unwrap();
            let listing = context
                .wait_future(fresh, super::super::common::PUMP_TIMEOUT)
                .unwrap()
                .unwrap();
            assert_eq!(listing.files().len(), 5);
            chooser.apply_listing(listing).unwrap();
            assert_eq!(chooser.get_current_folder(), Some(first));
        });
    }

    #[test]
    fn missing_folder_falls_back_to_parent_and_selects_nothing_missing() {
        on_app_stack(|| {
            let dir = sample_folder("fc-missing");
            let (context, chooser) = new_chooser(FileChooserAction::Open);
            chooser
                .set_current_folder(&dir.join("gone/deeper"))
                .unwrap();
            assert!(pump_until(&context, || chooser.get_current_folder()
                == Some(dir.clone())));
            settle(&context);
            assert!(chooser.get_filenames().unwrap().is_empty());
            let (context, chooser) = new_chooser(FileChooserAction::Open);
            chooser.set_current_folder(&dir.join("b.txt")).unwrap();
            assert!(pump_until(&context, || chooser
                .take_latest_result()
                .is_some()));
            assert_eq!(chooser.get_current_folder(), None, "a file is not a folder");
        });
    }

    #[test]
    fn up_into_subfolder_and_back_through_activation() {
        on_app_stack(|| {
            let dir = sample_folder("fc-activate");
            let (context, chooser) = new_chooser(FileChooserAction::Open);
            chooser.widget().set_visible(true).unwrap();
            load_folder(&context, &chooser, &dir);
            let activated = Rc::new(RefCell::new(Vec::new()));
            let sink = activated.clone();
            chooser.connect_file_activated(move |file| sink.borrow_mut().push(file.clone()));
            let task = chooser.activate_file(&location(&dir.join("sub"))).unwrap();
            assert!(task.is_some(), "activating a folder enters it");
            let sub = dir.join("sub");
            assert!(pump_until(&context, || chooser.get_current_folder()
                == Some(sub.clone())));
            settle(&context);
            assert_eq!(row_names(&chooser), vec!["inner.txt"]);
            let inner = location(&sub.join("inner.txt"));
            assert!(chooser.activate_file(&inner).unwrap().is_none());
            assert_eq!(*activated.borrow(), vec![inner.clone()]);
            assert_eq!(chooser.get_file().unwrap(), Some(inner));
            assert!(matches!(
                chooser.activate_file(&location(&dir.join("b.txt"))),
                Err(FileChooserError::UnknownFile)
            ));
        });
    }
}

mod v11_file_chooser_filters {
    use super::*;

    fn text_filter() -> FileFilter {
        let filter = FileFilter::new();
        filter.set_name(Some("Text"));
        filter.add_pattern("*.txt");
        filter
    }

    fn image_filter() -> FileFilter {
        let filter = FileFilter::new();
        filter.set_name(Some("Images"));
        filter.add_mime_type("image/png");
        filter
    }

    #[test]
    fn first_added_filter_becomes_current_and_hides_files() {
        on_app_stack(|| {
            let dir = sample_folder("fc-filter");
            let (context, chooser) = new_chooser(FileChooserAction::Open);
            load_folder(&context, &chooser, &dir);
            let text = text_filter();
            let images = image_filter();
            chooser.add_filter(&text).unwrap();
            chooser.add_filter(&images).unwrap();
            let listed = chooser.list_filters();
            assert_eq!(listed.len(), 2);
            assert!(listed[0].same_filter(&text) && listed[1].same_filter(&images));
            assert!(chooser.get_filter().unwrap().same_filter(&text));
            assert_eq!(row_names(&chooser), vec!["b.txt", "sub"]);
            chooser.set_filter(Some(&images)).unwrap();
            assert_eq!(row_names(&chooser), vec!["a.png", "sub"]);
            assert_eq!(visible_names(&chooser), vec!["a.png", "sub"]);
            chooser.set_filter(None).unwrap();
            assert_eq!(row_names(&chooser).len(), 4);
        });
    }

    #[test]
    fn duplicate_unknown_and_removed_filters_follow_gtk() {
        on_app_stack(|| {
            let (_context, chooser) = new_chooser(FileChooserAction::Open);
            let text = text_filter();
            let images = image_filter();
            chooser.add_filter(&text).unwrap();
            assert!(
                chooser.add_filter(&text).is_err(),
                "a filter is listed once"
            );
            assert_eq!(chooser.list_filters().len(), 1);
            let stranger = FileFilter::new();
            let _ = chooser.set_filter(Some(&stranger));
            assert!(
                chooser.get_filter().unwrap().same_filter(&text),
                "a filter outside a nonempty list is ignored"
            );
            assert!(chooser.remove_filter(&stranger).is_err());
            chooser.add_filter(&images).unwrap();
            chooser.remove_filter(&text).unwrap();
            assert!(
                chooser.get_filter().unwrap().same_filter(&images),
                "removing the current filter selects the first remaining one"
            );
            chooser.remove_filter(&images).unwrap();
            assert!(chooser.get_filter().is_none());
            assert!(chooser.list_filters().is_empty());
            chooser.set_filter(Some(&stranger)).unwrap();
            assert!(chooser.get_filter().unwrap().same_filter(&stranger));
        });
    }

    #[test]
    fn filter_change_notifies_filter_property() {
        on_app_stack(|| {
            let (_context, chooser) = new_chooser(FileChooserAction::Open);
            let count = Rc::new(Cell::new(0));
            let sink = count.clone();
            chooser.connect_property_notify(move |event| {
                if event.property == FileChooserProperty::Filter {
                    sink.set(sink.get() + 1);
                }
            });
            let text = text_filter();
            chooser.add_filter(&text).unwrap();
            assert_eq!(count.get(), 1, "the implicit current filter notifies");
            chooser.set_filter(Some(&text)).unwrap();
            assert_eq!(
                count.get(),
                2,
                "GTK's g_object_set notifies the same filter too"
            );
            chooser.set_filter(None).unwrap();
            assert_eq!(count.get(), 3);
        });
    }

    #[test]
    fn selecting_a_filtered_file_drops_the_filter() {
        on_app_stack(|| {
            let dir = sample_folder("fc-filter-select");
            let (context, chooser) = new_chooser(FileChooserAction::Open);
            load_folder(&context, &chooser, &dir);
            chooser.add_filter(&text_filter()).unwrap();
            chooser.select_filename(&dir.join("a.png")).unwrap();
            assert!(chooser.get_filter().is_none());
            assert_eq!(chooser.get_filename().unwrap(), Some(dir.join("a.png")));
            chooser.select_filename(&dir.join(".hidden.txt")).unwrap();
            assert!(
                chooser.get_show_hidden(),
                "selecting a hidden file reveals hidden files"
            );
            assert_eq!(
                chooser.get_filename().unwrap(),
                Some(dir.join(".hidden.txt"))
            );
        });
    }
}
