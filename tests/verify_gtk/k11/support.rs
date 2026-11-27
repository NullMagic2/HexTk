//! Module: hex_toolkit.tests.verify_gtk.k11.support
//! Purpose: Share the gtk-k11 chooser fixture tree, its explicit desktop places, the system MIME
//! database and the probe row key width of the chooser sweeps.
//! Created: 2026-11-23
//! Architecture: The probes (V/probes/gtk-k11/*.c) run in a bubblewrap sandbox that only sees
//! V/fixtures/k11 (fixture.sh). The tests rebuild the same tree under the runner's scratch HOME
//! (HOME/fixtures/k11) and hand every file chooser explicit DesktopPlaces made from it, so no
//! chooser discovers the process mount table, the real home or a mounted drive.

use crate::sweep::{Phase, Scene};
use hex_toolkit::file_chooser::FileChooserDesktopSettings;
use hex_toolkit::file_filter::{FilterMimeDatabase, FilterMimeSearchPath};
use hex_toolkit::places_sidebar::{DesktopBookmark, DesktopPlaces, PlaceLocation, UserDirectory};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::path::{Path, PathBuf};

/// The key fields of the gtk-k11 probe rows ("group|case|value").
pub const KEY_FIELDS: usize = 2;
const SCRATCH_HOME_MARKER: &str = "hextk-verify/home";
const SYSTEM_MIME_DIRECTORY: &str = "/usr/share/mime";
/// The fixture files (relative to HOME) and their contents, as fixture.sh writes them.
pub const FIXTURE_FILES: [(&str, &str); 6] = [
    ("Documents/a.txt", "alpha\n"),
    ("Documents/b.png", "png-ish\n"),
    ("Documents/notes.c", "int main;\n"),
    ("Documents/.hidden.txt", "hidden\n"),
    ("Documents/sub/inner.txt", "inner\n"),
    ("Desktop/d.txt", "desk\n"),
];
const FIXTURE_FOLDERS: [&str; 6] = [
    "Desktop",
    "Documents/sub",
    "Music",
    ".config/gtk-3.0",
    ".local/share",
    ".cache",
];

/// The runner's scratch HOME; panics for any other HOME, so the fixture never lands elsewhere.
pub fn scratch_home() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").expect("the runner exports HOME"));
    assert!(
        home.to_string_lossy().contains(SCRATCH_HOME_MARKER),
        "gtk-k11 tests need the scratch HOME, got {home:?}"
    );
    home
}

/// The fixture tree of one test: HOME/fixtures/k11/<name>/home, rebuilt as fixture.sh builds
/// V/fixtures/k11/home (files, user dirs, one bookmark "Sub" for Documents/sub).
pub struct Fixture {
    pub home: PathBuf,
}

impl Fixture {
    pub fn build(name: &str) -> Self {
        let root = scratch_home().join("fixtures").join("k11").join(name);
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        for folder in FIXTURE_FOLDERS {
            std::fs::create_dir_all(home.join(folder)).expect("fixture folder");
        }
        for (path, text) in FIXTURE_FILES {
            std::fs::write(home.join(path), text).expect("fixture file");
        }
        Self { home }
    }

    pub fn path(&self, relative: &str) -> PathBuf {
        self.home.join(relative)
    }

    /// The places fixture.sh's user-dirs.dirs and bookmarks file describe, never discovered.
    pub fn places(&self) -> DesktopPlaces {
        let sub = PlaceLocation::from_uri(&file_uri(&self.path("Documents/sub"))).unwrap();
        DesktopPlaces {
            home: Some(self.home.clone()),
            user_directories: vec![
                (UserDirectory::Desktop, self.path("Desktop")),
                (UserDirectory::Documents, self.path("Documents")),
                (UserDirectory::Music, self.path("Music")),
            ],
            bookmarks: vec![DesktopBookmark {
                location: sub,
                label: Some("Sub".to_owned()),
            }],
            bookmarks_file: Some(self.path(".config/gtk-3.0/bookmarks")),
            ..DesktopPlaces::default()
        }
    }

    pub fn desktop(&self) -> FileChooserDesktopSettings {
        FileChooserDesktopSettings::with_places(self.places())
    }
}

/// A plain file URI of an ASCII fixture path.
pub fn file_uri(path: &Path) -> String {
    format!("file://{}", path.display())
}

thread_local! {
    static SYSTEM_MIME: FilterMimeDatabase = {
        let directories = [PathBuf::from(SYSTEM_MIME_DIRECTORY)];
        let search = FilterMimeSearchPath::from_mime_directories(&directories).unwrap();
        search.load().expect("system MIME database").database
    };
}

/// The host shared-mime-info database, as GTK's GIO reads it through XDG_DATA_DIRS; loaded
/// once per test thread.
pub fn system_mime() -> FilterMimeDatabase {
    SYSTEM_MIME.with(FilterMimeDatabase::clone)
}

pub fn flag(value: bool) -> String {
    u8::from(value).to_string()
}

/// One shown toplevel reused by every row of a sweep: a row's widget becomes its child, maps,
/// then is hidden or destroyed for the phase; mapping a child is far cheaper than a toplevel.
pub struct Stage<'a> {
    scene: &'a Scene,
    window: Window,
}

impl<'a> Stage<'a> {
    pub fn new(scene: &'a Scene) -> Self {
        let window = scene.window();
        window.widget().show().unwrap();
        let widget = window.widget();
        assert!(scene.settle_until(|| widget.get_mapped()), "the stage maps");
        Self { scene, window }
    }

    pub fn scene(&self) -> &'a Scene {
        self.scene
    }

    /// Puts the widget into the phase (Unrealized leaves it unparented); the returned guard
    /// takes it out of the stage again.
    pub fn place(&self, child: &OwnedWidget, phase: Phase) -> Placement<'_> {
        if phase == Phase::Unrealized {
            return Placement { window: None };
        }
        let widget = child.widget_state();
        self.window.set_child(Some(child)).unwrap();
        widget.show().unwrap();
        assert!(
            self.scene.settle_until(|| widget.get_mapped()),
            "the row widget maps"
        );
        match phase {
            Phase::Hidden => widget.hide().unwrap(),
            Phase::Destroyed | Phase::OwnerDropped => widget.destroy(),
            _ => {}
        }
        Placement {
            window: Some(&self.window),
        }
    }
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        self.window.widget().destroy();
    }
}

pub struct Placement<'a> {
    window: Option<&'a Window>,
}

impl Drop for Placement<'_> {
    fn drop(&mut self) {
        if let Some(window) = self.window {
            let _ = window.set_child(None);
        }
    }
}
