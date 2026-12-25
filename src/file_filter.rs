//! File/recent filters, XDG MIME database (cache/text/globs), and UTF-8 glob matching.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::ops::BitOr;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

pub(crate) const MAX_MIME_DATA_BYTES: usize = 1_048_576;
pub(crate) const MIME_SNIFF_BYTES: usize = 4096;
const MIME_WATCH_NAMES: &[&str] = &[
    "mime.cache", "aliases", "subclasses", "icons", "generic-icons", "globs", "globs2", "magic",
];
const MIME_PLAIN_TEXT: &str = "text/plain";
const MIME_BINARY_STREAM: &str = "application/octet-stream";
const FILTER_DIR_SEPARATOR: char = if cfg!(windows) { '\\' } else { '/' };
const PATTERN_RULE: u32 = 0;
const MIME_RULE: u32 = 1;

fn filter_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Model, kind, msg)
}

fn cache_err(offset: usize) -> ToolkitError {
    ToolkitError::message(
        ErrorDomain::Model,
        ErrorKind::InvalidArgument,
        format!("filter: invalid mime cache (offset={offset:?})"),
    )
}

macro_rules! define_filter_flags {
    ($name:ident, $all:expr, $( $flag:ident = $val:expr ),* $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
        pub struct $name(u32);
        impl $name {
            pub const NONE: Self = Self(0);
            $( pub const $flag: Self = Self($val); )*
            pub const ALL: Self = Self($all);
            pub fn bits(self) -> u32 { self.0 }
            pub fn from_bits(bits: u32) -> Result<Self, ToolkitError> {
                if bits & !Self::ALL.0 != 0 {
                    return Err(filter_err(ErrorKind::InvalidArgument, "filter: invalid flags"));
                }
                Ok(Self(bits))
            }
            pub fn contains(self, flags: Self) -> bool { self.0 & flags.0 == flags.0 }
        }
        impl BitOr for $name {
            type Output = Self;
            fn bitor(self, rhs: Self) -> Self { Self(self.0 | rhs.0) }
        }
    };
}

define_filter_flags!(FileFilterFlags, 15, FILENAME = 1, URI = 2, DISPLAY_NAME = 4, MIME_TYPE = 8);
define_filter_flags!(RecentFilterFlags, 63, URI = 1, DISPLAY_NAME = 2, MIME_TYPE = 4, APPLICATION = 8, GROUP = 16, AGE = 32);

#[derive(Clone, Copy, Debug, Default)]
pub struct FileFilterInfo<'a> {
    pub filename: Option<&'a str>,
    pub uri: Option<&'a str>,
    pub display_name: Option<&'a str>,
    pub mime_type: Option<&'a str>,
}

impl FileFilterInfo<'_> {
    pub fn contains(&self) -> FileFilterFlags {
        FileFilterFlags(
            u32::from(self.filename.is_some())
                | (u32::from(self.uri.is_some()) << 1)
                | (u32::from(self.display_name.is_some()) << 2)
                | (u32::from(self.mime_type.is_some()) << 3),
        )
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct RecentFilterInfo<'a> {
    pub uri: Option<&'a str>,
    pub display_name: Option<&'a str>,
    pub mime_type: Option<&'a str>,
    pub applications: Option<&'a [String]>,
    pub groups: Option<&'a [String]>,
    pub age: Option<i32>,
}

impl RecentFilterInfo<'_> {
    pub fn contains(&self) -> RecentFilterFlags {
        RecentFilterFlags(
            u32::from(self.uri.is_some())
                | (u32::from(self.display_name.is_some()) << 1)
                | (u32::from(self.mime_type.is_some()) << 2)
                | (u32::from(self.applications.is_some()) << 3)
                | (u32::from(self.groups.is_some()) << 4)
                | (u32::from(self.age.is_some()) << 5),
        )
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FilterMimeSearchPath {
    directories: Vec<PathBuf>,
}

#[derive(Debug)]
pub struct FilterMimeSnapshot {
    pub search_path: FilterMimeSearchPath,
    pub database: FilterMimeDatabase,
    #[allow(dead_code)]
    pub uses_caches: bool,
    #[allow(dead_code)]
    stamps: Option<Vec<Option<SystemTime>>>,
}

impl FilterMimeSearchPath {
    pub fn from_mime_directories(directories: &[PathBuf]) -> Result<Self, ToolkitError> {
        let current = std::env::current_dir().map_err(|err| {
            ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidGeometry, format!("filter mime load: current directory: {err:?}"))
        })?;
        Ok(Self { directories: directories.iter().map(|d| current.join(d)).collect() })
    }

    pub fn content_type_description(&self, database: &FilterMimeDatabase, mime: &str) -> String {
        let canonical = database.canonical(mime);
        if validate_mime(canonical).is_ok() {
            for dir in &self.directories {
                if let Ok(Some(bytes)) = read_mime_file(&dir.join(format!("{canonical}.xml"))) {
                    if let Some(comment) = std::str::from_utf8(&bytes).ok().and_then(mime_comment) {
                        return comment;
                    }
                }
            }
        }
        format!("{mime} type")
    }

    fn observe(&self) -> Option<Vec<Option<SystemTime>>> {
        let mut stamps = Vec::new();
        for dir in &self.directories {
            for name in std::iter::once(None).chain(MIME_WATCH_NAMES.iter().map(Some)) {
                let path = name.map_or_else(|| dir.clone(), |n| dir.join(n));
                stamps.push(match std::fs::metadata(path) {
                    Ok(m) => Some(m.modified().ok()?),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                    Err(_) => return None,
                });
            }
        }
        Some(stamps)
    }

    pub fn load(&self) -> Result<FilterMimeSnapshot, ToolkitError> {
        let mut stamps = self.observe();
        let (mut cached, mut text, mut globs) = (Vec::new(), Vec::new(), Vec::new());
        let mut read = |path: PathBuf| match read_mime_file(&path) {
            Ok(bytes) => bytes,
            Err(_) => { stamps = None; None }
        };
        for dir in &self.directories {
            let glob_layer = [("globs2", true), ("globs", false)].iter().find_map(|(name, weighted)| {
                let bytes = read(dir.join(name))?;
                FilterMimeDatabase::from_globs(std::str::from_utf8(&bytes).ok()?, *weighted).ok()
            });
            globs.extend(glob_layer);
            if let Some(layer) = read(dir.join("mime.cache")).and_then(|b| FilterMimeDatabase::from_cache(&b).ok()) {
                cached.push(layer);
                continue;
            }
            for name in ["aliases", "subclasses", "icons", "generic-icons"] {
                let Some(bytes) = read(dir.join(name)) else { continue; };
                let Ok(data) = std::str::from_utf8(&bytes) else { continue; };
                let layer = match name {
                    "aliases" => FilterMimeDatabase::from_shared_mime_info(data, ""),
                    "subclasses" => FilterMimeDatabase::from_shared_mime_info("", data),
                    "icons" => FilterMimeDatabase::from_icon_metadata(data, ""),
                    _ => FilterMimeDatabase::from_icon_metadata("", data),
                };
                text.extend(layer.ok());
            }
        }
        let uses_caches = !cached.is_empty();
        let mut database = FilterMimeDatabase::new();
        for layer in if uses_caches { &cached } else { &text } {
            database.merge_first(layer)?;
        }
        for layer in &globs {
            database.merge_first(layer)?;
        }
        Ok(FilterMimeSnapshot { search_path: self.clone(), database, uses_caches, stamps })
    }
}

fn read_mime_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut opts = File::options();
    opts.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(0o4000);
    }
    let file = match opts.open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut bytes = Vec::new();
    file.take((MAX_MIME_DATA_BYTES + 1) as u64).read_to_end(&mut bytes)?;
    if bytes.len() > MAX_MIME_DATA_BYTES {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(Some(bytes))
}

#[derive(Clone, Debug, Default)]
pub struct FilterMimeDatabase {
    aliases: BTreeMap<String, String>,
    parents: BTreeMap<String, Vec<String>>,
    icons: BTreeMap<String, String>,
    generic_icons: BTreeMap<String, String>,
    globs: Vec<MimeGlob>,
    no_globs: BTreeSet<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MimeGlob {
    pub weight: u32,
    pub mime: String,
    pub pattern: String,
    pub case_sensitive: bool,
}

impl MimeGlob {
    fn literal(&self) -> bool { !self.pattern.contains(['*', '?', '[']) }
    fn suffix(&self) -> Option<&str> {
        let s = self.pattern.strip_prefix('*')?;
        (!s.is_empty() && !s.contains(['*', '?', '['])).then_some(s)
    }
    fn folded(&self, text: &str) -> String {
        if self.case_sensitive { text.to_owned() } else { text.to_lowercase() }
    }
}

impl FilterMimeDatabase {
    pub fn new() -> Self { Self::default() }

    pub fn from_shared_mime_info(aliases: &str, subclasses: &str) -> Result<Self, ToolkitError> {
        let mut db = Self::new();
        for (text, alias) in [(aliases, true), (subclasses, false)] {
            for (line, row) in text.lines().enumerate() {
                let row = row.split('#').next().unwrap_or("").trim();
                if row.is_empty() { continue; }
                let fields: Vec<&str> = row.split_whitespace().collect();
                let [child, parent] = fields[..] else {
                    return Err(ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("filter: invalid mime data (line={:?})", line + 1)));
                };
                if alias { db.add_alias(child, parent)?; } else { db.add_subclass(child, parent)?; }
            }
        }
        Ok(db)
    }

    pub fn from_icon_metadata(icons: &str, generic_icons: &str) -> Result<Self, ToolkitError> {
        let mut db = Self::new();
        for (text, generic) in [(icons, false), (generic_icons, true)] {
            for (line, row) in text.split_terminator('\n').enumerate() {
                if row.starts_with('#') { continue; }
                let Some((mime, name)) = row.split_once(':') else { continue; };
                db.add_icon_name(mime, name, generic).map_err(|_| {
                    ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("filter: invalid mime data (line={:?})", line + 1))
                })?;
            }
        }
        Ok(db)
    }

    pub fn from_cache(bytes: &[u8]) -> Result<Self, ToolkitError> {
        let cache = MimeCacheReader::new(bytes)?;
        let mut db = Self::new();
        let (aliases, count) = cache.table(4)?;
        for row in 0..count {
            let rec = aliases + row * 8;
            db.add_alias(cache.string(cache.word(rec)?)?, cache.string(cache.word(rec + 4)?)?)?;
        }
        let (parents, count) = cache.table(8)?;
        for row in 0..count {
            let rec = parents + row * 8;
            let child = cache.string(cache.word(rec)?)?;
            let (values, pcount) = cache.list(cache.word(rec + 4)?, 4)?;
            for p in 0..pcount {
                db.add_subclass(child, cache.string(cache.word(values + p * 4)?)?)?;
            }
        }
        for (header, generic) in [(32, false), (36, true)] {
            let (entries, count) = cache.table(header)?;
            for row in 0..count {
                let rec = entries + row * 8;
                db.add_icon_name(cache.string(cache.word(rec)?)?, cache.text(cache.word(rec + 4)?)?, generic)?;
            }
        }
        Ok(db)
    }

    fn merge_first(&mut self, layer: &Self) -> Result<(), ToolkitError> {
        let mut staged = self.clone();
        for (alias, canonical) in &layer.aliases {
            if !staged.aliases.contains_key(alias) { staged.add_alias(alias, canonical)?; }
        }
        for (child, parents) in &layer.parents {
            for parent in parents { staged.add_subclass(child, parent)?; }
        }
        for (mime, name) in &layer.icons {
            staged.icons.entry(mime.clone()).or_insert_with(|| name.clone());
        }
        for (mime, name) in &layer.generic_icons {
            staged.generic_icons.entry(mime.clone()).or_insert_with(|| name.clone());
        }
        for glob in &layer.globs {
            if !staged.no_globs.contains(&glob.mime) && !staged.globs.contains(glob) {
                staged.globs.push(glob.clone());
            }
        }
        staged.no_globs.extend(layer.no_globs.iter().cloned());
        *self = staged;
        Ok(())
    }

    pub fn from_globs(text: &str, weighted: bool) -> Result<Self, ToolkitError> {
        let mut db = Self::new();
        for (line, row) in text.lines().enumerate() {
            if row.is_empty() || row.starts_with('#') { continue; }
            let invalid = ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("filter: invalid mime data (line={:?})", line + 1));
            let mut fields = row.splitn(if weighted { 4 } else { 2 }, ':');
            let weight = if weighted {
                fields.next().ok_or_else(|| invalid.clone())?.parse::<u32>().map_err(|_| invalid.clone())?
            } else { 50 };
            let (Some(mime), Some(pattern)) = (fields.next(), fields.next()) else { return Err(invalid); };
            validate_mime(mime).map_err(|_| invalid.clone())?;
            if pattern == "__NOGLOBS__" {
                db.no_globs.insert(mime.to_owned());
                continue;
            }
            let case_sensitive = fields.next().is_some_and(|f| f.split(',').any(|x| x == "cs"));
            db.add_glob(MimeGlob { weight, mime: mime.to_owned(), pattern: pattern.to_owned(), case_sensitive })?;
        }
        Ok(db)
    }

    pub fn add_glob(&mut self, glob: MimeGlob) -> Result<(), ToolkitError> {
        validate_mime(&glob.mime)?;
        if glob.pattern.is_empty() { return Err(filter_err(ErrorKind::InvalidArgument, "filter: invalid mime")); }
        if !self.globs.contains(&glob) { self.globs.push(glob); }
        Ok(())
    }

    pub fn globs(&self) -> &[MimeGlob] { &self.globs }

    pub fn types_for_file_name(&self, name: &str) -> Vec<String> {
        if let Some(g) = self.globs.iter().find(|g| g.literal() && g.folded(name) == g.folded(&g.pattern)) {
            return vec![g.mime.clone()];
        }
        let (mut best_len, mut found) = (0usize, Vec::new());
        for g in &self.globs {
            let Some(suffix) = g.suffix() else { continue; };
            if !g.folded(name).ends_with(&g.folded(suffix)) { continue; }
            let len = suffix.chars().count();
            if len > best_len { best_len = len; found.clear(); }
            if len == best_len { found.push(g); }
        }
        if found.is_empty() {
            found = self.globs.iter()
                .filter(|g| !g.literal() && g.suffix().is_none() && GlobPattern::new(&g.folded(&g.pattern)).matches(&g.folded(name)))
                .collect();
        }
        let top = found.iter().map(|g| g.weight).max().unwrap_or(0);
        let mut types = Vec::new();
        for g in found.into_iter().filter(|g| g.weight == top) {
            if !types.contains(&g.mime) { types.push(g.mime.clone()); }
        }
        types
    }

    pub fn guess_content_type(&self, name: Option<&str>, data: Option<&[u8]>) -> (String, bool) {
        let candidates = name.map_or_else(Vec::new, |n| self.types_for_file_name(n));
        if let [only] = &candidates[..] { return (only.clone(), false); }
        let sniffed = data.map(|d| {
            if d.is_empty() { "application/x-zerosize" }
            else if looks_like_text(d) { MIME_PLAIN_TEXT }
            else { MIME_BINARY_STREAM }
        });
        match (candidates.first(), sniffed) {
            (None, Some(s)) => (s.to_owned(), s == MIME_BINARY_STREAM),
            (None, None) => (MIME_BINARY_STREAM.to_owned(), true),
            (Some(first), s) => (s.and_then(|s| candidates.iter().find(|c| self.is_a(c, s))).unwrap_or(first).clone(), true),
        }
    }

    pub fn query_file_content_type(&self, path: &Path) -> io::Result<String> {
        let link = std::fs::symlink_metadata(path)?;
        let meta = match std::fs::metadata(path) {
            Ok(m) => m,
            Err(_) if link.file_type().is_symlink() => return Ok("inode/symlink".to_owned()),
            Err(e) => return Err(e),
        };
        if let Some(special) = special_content_type(&meta) { return Ok(special.to_owned()); }
        if meta.len() == 0 { return Ok("application/x-zerosize".to_owned()); }
        let name = path.file_name().map(|n| n.to_string_lossy());
        let (guess, uncertain) = self.guess_content_type(name.as_deref(), None);
        if !uncertain { return Ok(guess); }
        let mut data = Vec::new();
        File::open(path)?.take(MIME_SNIFF_BYTES as u64).read_to_end(&mut data)?;
        Ok(self.guess_content_type(name.as_deref(), Some(&data)).0)
    }

    pub fn generic_icon_name(&self, mime: &str) -> String {
        let mime = self.canonical(mime);
        self.generic_icons.get(mime).cloned().unwrap_or_else(|| {
            format!("{}-x-generic", mime.split_once('/').map_or(mime, |(m, _)| m))
        })
    }

    pub fn add_icon_name(&mut self, mime: &str, name: &str, generic: bool) -> Result<(), ToolkitError> {
        validate_mime(mime)?;
        (if generic { &mut self.generic_icons } else { &mut self.icons }).insert(mime.to_owned(), name.to_owned());
        Ok(())
    }

    pub fn icon_names(&self, mime: &str) -> Vec<String> {
        let mime = self.canonical(mime);
        let mut initial = Vec::with_capacity(3);
        if let Some(name) = self.icons.get(mime) { initial.push(name.clone()); }
        initial.push(mime.replace('/', "-"));
        initial.push(self.generic_icon_name(mime));
        let mut names = Vec::with_capacity(6);
        for name in initial.into_iter().filter(|n| !n.is_empty()) {
            let base = name.strip_suffix("-symbolic").unwrap_or(&name);
            if !names.iter().any(|o| o == base) { names.push(name); }
        }
        let mut variants = Vec::with_capacity(3);
        for name in names.iter().rev() {
            let v = name.strip_suffix("-symbolic").map_or_else(|| format!("{name}-symbolic"), str::to_owned);
            if !names.contains(&v) && !variants.contains(&v) { variants.insert(0, v); }
        }
        names.extend(variants);
        names
    }

    pub fn add_alias(&mut self, alias: &str, canonical: &str) -> Result<(), ToolkitError> {
        validate_mime(alias)?;
        validate_mime(canonical)?;
        let (mut cur, mut visited) = (canonical, BTreeSet::new());
        while cur != alias && visited.insert(cur) {
            match self.aliases.get(cur) { Some(next) => cur = next, None => break }
        }
        if cur == alias || self.aliases.contains_key(cur) {
            return Err(filter_err(ErrorKind::Cycle, "filter: mime alias cycle"));
        }
        self.aliases.insert(alias.to_owned(), canonical.to_owned());
        Ok(())
    }

    pub fn add_subclass(&mut self, child: &str, parent: &str) -> Result<(), ToolkitError> {
        validate_mime(child)?;
        validate_mime(parent)?;
        let parents = self.parents.entry(child.to_owned()).or_default();
        if !parents.iter().any(|e| e == parent) { parents.push(parent.to_owned()); }
        Ok(())
    }

    fn unalias_once<'a>(&'a self, mime: &'a str) -> &'a str {
        self.aliases.get(mime).map_or(mime, String::as_str)
    }

    fn matches_filter_mime(&self, mime: &str, parent: &str) -> bool {
        let mut pending = vec![(self.unalias_once(mime), self.unalias_once(parent))];
        let mut seen = BTreeSet::new();
        while let Some((c, b)) = pending.pop() {
            let (c, b) = (self.unalias_once(c), self.unalias_once(b));
            if !seen.insert((c, b)) { continue; }
            if mime_supertype_matches(c, b) { return true; }
            if let Some(parents) = self.parents.get(c) {
                pending.extend(parents.iter().rev().map(|p| (p.as_str(), b)));
            }
        }
        false
    }

    fn canonical<'a>(&'a self, mut mime: &'a str) -> &'a str {
        while let Some(next) = self.aliases.get(mime) { mime = next; }
        mime
    }

    pub fn is_a(&self, mime: &str, parent: &str) -> bool {
        let parent = self.canonical(parent);
        let (mut pending, mut visited) = (vec![mime], BTreeSet::new());
        while let Some(c) = pending.pop() {
            let c = self.canonical(c);
            if mime_supertype_matches(c, parent) { return true; }
            if !visited.insert(c) { continue; }
            if let Some(parents) = self.parents.get(c) { pending.extend(parents.iter().map(String::as_str)); }
        }
        false
    }
}

fn mime_supertype_matches(candidate: &str, parent: &str) -> bool {
    candidate == parent
        || (parent == MIME_PLAIN_TEXT && candidate.starts_with("text/"))
        || (parent == MIME_BINARY_STREAM && !candidate.starts_with("inode/"))
        || (parent.ends_with("/*") && candidate.find('/').is_some_and(|s| parent.as_bytes().starts_with(&candidate.as_bytes()[..=s])))
}

fn looks_like_text(data: &[u8]) -> bool {
    data.iter().all(|b| !b.is_ascii_control() || b.is_ascii_whitespace() || *b == 0x08)
}

#[cfg(unix)]
fn special_content_type(meta: &std::fs::Metadata) -> Option<&'static str> {
    use std::os::unix::fs::FileTypeExt;
    let k = meta.file_type();
    if k.is_dir() { Some("inode/directory") }
    else if k.is_char_device() { Some("inode/chardevice") }
    else if k.is_block_device() { Some("inode/blockdevice") }
    else if k.is_fifo() { Some("inode/fifo") }
    else if k.is_socket() { Some("inode/socket") }
    else { None }
}

#[cfg(not(unix))]
fn special_content_type(meta: &std::fs::Metadata) -> Option<&'static str> {
    meta.is_dir().then_some("inode/directory")
}

fn mime_comment(xml: &str) -> Option<String> {
    let mut rest = xml;
    while let Some(start) = rest.find("<comment") {
        let tail = &rest[start + 8..];
        let close = tail.find('>')?;
        let (attrs, body) = (&tail[..close], &tail[close + 1..]);
        let end = body.find("</comment>")?;
        if !attrs.contains("xml:lang") && !attrs.ends_with('/') {
            let text = body[..end]
                .replace("&lt;", "<").replace("&gt;", ">")
                .replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&");
            return Some(text.trim().to_owned());
        }
        rest = &body[end..];
    }
    None
}

struct MimeCacheReader<'a>(&'a [u8]);

impl<'a> MimeCacheReader<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, ToolkitError> {
        if bytes.len() < 40 { return Err(cache_err(bytes.len())); }
        let major = u16::from_be_bytes([bytes[0], bytes[1]]);
        let minor = u16::from_be_bytes([bytes[2], bytes[3]]);
        if major != 1 || !(1..=2).contains(&minor) {
            return Err(ToolkitError::message(ErrorDomain::Model, ErrorKind::Io, format!("filter: mime cache version (major={major:?}, minor={minor:?})")));
        }
        Ok(Self(bytes))
    }

    fn word(&self, offset: usize) -> Result<usize, ToolkitError> {
        let v = offset.checked_add(4).and_then(|end| self.0.get(offset..end)).filter(|_| offset % 4 == 0).ok_or_else(|| cache_err(offset))?;
        Ok(u32::from_be_bytes([v[0], v[1], v[2], v[3]]) as usize)
    }

    fn table(&self, header: usize) -> Result<(usize, usize), ToolkitError> {
        self.list(self.word(header)?, 8)
    }

    fn list(&self, offset: usize, width: usize) -> Result<(usize, usize), ToolkitError> {
        if offset < 40 { return Err(cache_err(offset)); }
        let count = self.word(offset)?;
        let entries = offset + 4;
        count.checked_mul(width).and_then(|len| entries.checked_add(len)).filter(|&end| end <= self.0.len()).ok_or_else(|| cache_err(offset))?;
        Ok((entries, count))
    }

    fn string(&self, offset: usize) -> Result<&'a str, ToolkitError> {
        let v = self.text(offset)?;
        validate_mime(v)?;
        Ok(v)
    }

    fn text(&self, offset: usize) -> Result<&'a str, ToolkitError> {
        let tail = self.0.get(offset..).filter(|_| offset >= 40).ok_or_else(|| cache_err(offset))?;
        let end = tail.iter().position(|&b| b == 0).ok_or_else(|| cache_err(offset))?;
        std::str::from_utf8(&tail[..end]).map_err(|_| cache_err(offset))
    }
}

type FileCallback = dyn for<'a> Fn(&FileFilterInfo<'a>) -> bool;
type RecentCallback = dyn for<'a> Fn(&RecentFilterInfo<'a>) -> bool;

enum RuleValue {
    Pattern(GlobPattern),
    Mime(String),
    DecoderMime(Vec<String>),
    Application(String),
    Group(String),
    Age(i32),
    FileCustom(Box<FileCallback>),
    RecentCustom(Box<RecentCallback>),
}

struct FilterRule {
    needed: u32,
    value: RuleValue,
}

impl FilterRule {
    fn matches_common(&self, display_name: Option<&str>, mime_type: Option<&str>, mime: &FilterMimeDatabase) -> bool {
        match &self.value {
            RuleValue::Pattern(p) => display_name.is_some_and(|n| p.matches(n)),
            RuleValue::Mime(parent) => mime_type.is_some_and(|v| mime.matches_filter_mime(v, parent)),
            RuleValue::DecoderMime(types) => mime_type.is_some_and(|v| types.iter().any(|m| m == v)),
            _ => false,
        }
    }
}

#[derive(Default)]
struct FilterState {
    revision: u64,
    name: Option<String>,
    rules: Vec<Rc<FilterRule>>,
    needed: u32,
}

#[derive(Clone, Default)]
struct FilterCore(Rc<RefCell<FilterState>>);

impl FilterCore {
    fn add(&self, needed: u32, value: RuleValue) {
        let mut s = self.0.borrow_mut();
        s.needed |= needed;
        s.rules.push(Rc::new(FilterRule { needed, value }));
        s.revision = s.revision.wrapping_add(1);
    }

    fn evaluate(&self, contains: u32, mut matches: impl FnMut(&FilterRule) -> bool) -> bool {
        let mut index = 0;
        loop {
            let Some(rule) = self.0.borrow().rules.get(index).cloned() else { return false; };
            index += 1;
            if contains & rule.needed == rule.needed && matches(&rule) { return true; }
        }
    }
}

fn pixbuf_mime_types() -> RuleValue {
    let types = crate::image::ImageFormat::supported().iter().filter(|f| f.is_loadable()).flat_map(|f| f.mime_types());
    RuleValue::DecoderMime(types.map(|m| (*m).to_owned()).collect())
}

fn decoder_types(types: &[&str]) -> Result<RuleValue, ToolkitError> {
    for mime in types { validate_mime(mime)?; }
    Ok(RuleValue::DecoderMime(types.iter().map(|m| (*m).to_owned()).collect()))
}

#[derive(Clone, Default)]
pub struct FileFilter(FilterCore);

#[derive(Clone, Default)]
pub struct RecentFilter(FilterCore);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileFilterVariantRule {
    pub kind: u32,
    pub value: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileFilterVariant {
    pub name: String,
    pub rules: Vec<FileFilterVariantRule>,
}

macro_rules! impl_common_filter {
    ($ty:ident, $flags:ident) => {
        impl $ty {
            pub fn new() -> Self { Self::default() }
            pub fn same_filter(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0.0, &other.0.0) }
            pub fn revision(&self) -> u64 { self.0.0.borrow().revision }
            pub fn get_name(&self) -> Option<String> { self.0.0.borrow().name.clone() }
            pub fn set_name(&self, name: Option<&str>) {
                let mut s = self.0.0.borrow_mut();
                s.name = name.map(str::to_owned);
                s.revision = s.revision.wrapping_add(1);
            }
            pub fn get_needed(&self) -> $flags { $flags(self.0.0.borrow().needed) }
            pub fn add_pattern(&self, pattern: &str) {
                self.0.add($flags::DISPLAY_NAME.0, RuleValue::Pattern(GlobPattern::new(pattern)));
            }
            pub fn add_mime_type(&self, mime: &str) {
                self.0.add($flags::MIME_TYPE.0, RuleValue::Mime(mime.to_owned()));
            }
            pub fn add_pixbuf_formats(&self) {
                self.0.add($flags::MIME_TYPE.0, pixbuf_mime_types());
            }
            pub fn add_decoder_mime_types(&self, types: &[&str]) -> Result<(), ToolkitError> {
                self.0.add($flags::MIME_TYPE.0, decoder_types(types)?);
                Ok(())
            }
        }
    };
}

impl_common_filter!(FileFilter, FileFilterFlags);
impl_common_filter!(RecentFilter, RecentFilterFlags);

impl FileFilter {
    pub fn add_custom<F>(&self, needed: FileFilterFlags, callback: F)
    where F: for<'a> Fn(&FileFilterInfo<'a>) -> bool + 'static {
        self.0.add(needed.0, RuleValue::FileCustom(Box::new(callback)));
    }

    pub fn filter(&self, info: &FileFilterInfo<'_>, mime: &FilterMimeDatabase) -> bool {
        self.0.evaluate(info.contains().0, |rule| match &rule.value {
            RuleValue::FileCustom(cb) => cb(info),
            _ => rule.matches_common(info.display_name, info.mime_type, mime),
        })
    }

    pub fn to_gvariant(&self) -> Result<FileFilterVariant, ToolkitError> {
        let state = self.0.0.borrow();
        let name = state.name.clone().ok_or_else(|| filter_err(ErrorKind::InvalidText, "filter: unnamed variant"))?;
        let mut rules = Vec::new();
        for entry in &state.rules {
            match &entry.value {
                RuleValue::Pattern(p) => rules.push(FileFilterVariantRule { kind: PATTERN_RULE, value: p.source.clone() }),
                RuleValue::Mime(m) => rules.push(FileFilterVariantRule { kind: MIME_RULE, value: m.clone() }),
                RuleValue::DecoderMime(ts) => rules.extend(ts.iter().map(|m| FileFilterVariantRule { kind: MIME_RULE, value: m.clone() })),
                _ => {}
            }
        }
        Ok(FileFilterVariant { name, rules })
    }

    pub fn new_from_gvariant(variant: &FileFilterVariant) -> Self {
        let filter = Self::new();
        filter.set_name(Some(&variant.name));
        for rule in &variant.rules {
            match rule.kind {
                PATTERN_RULE => filter.add_pattern(&rule.value),
                MIME_RULE => filter.add_mime_type(&rule.value),
                _ => {}
            }
        }
        filter
    }
}

impl RecentFilter {
    pub fn add_application(&self, application: &str) {
        self.0.add(RecentFilterFlags::APPLICATION.0, RuleValue::Application(application.to_owned()));
    }
    pub fn add_group(&self, group: &str) {
        self.0.add(RecentFilterFlags::GROUP.0, RuleValue::Group(group.to_owned()));
    }
    pub fn add_age(&self, days: i32) {
        self.0.add(RecentFilterFlags::AGE.0, RuleValue::Age(days));
    }
    pub fn add_custom<F>(&self, needed: RecentFilterFlags, callback: F)
    where F: for<'a> Fn(&RecentFilterInfo<'a>) -> bool + 'static {
        self.0.add(needed.0, RuleValue::RecentCustom(Box::new(callback)));
    }

    pub fn filter(&self, info: &RecentFilterInfo<'_>, mime: &FilterMimeDatabase) -> bool {
        self.0.evaluate(info.contains().0, |rule| match &rule.value {
            RuleValue::Application(n) => info.applications.is_some_and(|a| a.iter().any(|x| x == n)),
            RuleValue::Group(n) => info.groups.is_some_and(|g| g.iter().any(|x| x == n)),
            RuleValue::Age(days) => info.age.is_some_and(|age| age != -1 && age < *days),
            RuleValue::RecentCustom(cb) => cb(info),
            _ => rule.matches_common(info.display_name, info.mime_type, mime),
        })
    }
}

fn validate_mime(mime: &str) -> Result<(), ToolkitError> {
    let valid = |v: &str| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b));
    match mime.split_once('/') {
        Some((media, sub)) if valid(media) && valid(sub) => Ok(()),
        _ => Err(filter_err(ErrorKind::InvalidArgument, "filter: invalid mime")),
    }
}

enum GlobToken {
    Literal(char),
    Any,
    Star,
    Class { inverted: bool, ranges: Vec<(char, char)> },
    Invalid,
}

struct GlobPattern {
    source: String,
    tokens: Vec<GlobToken>,
}

impl GlobPattern {
    fn new(source: &str) -> Self {
        let chars: Vec<char> = source.chars().collect();
        let (mut tokens, mut index) = (Vec::new(), 0);
        while index < chars.len() {
            let ch = chars[index];
            index += 1;
            tokens.push(match ch {
                '?' => GlobToken::Any,
                '*' => GlobToken::Star,
                '\\' if cfg!(unix) => match chars.get(index) {
                    Some(&c) => { index += 1; GlobToken::Literal(c) }
                    None => GlobToken::Invalid,
                },
                '[' => parse_class(&chars, &mut index),
                ch => GlobToken::Literal(ch),
            });
        }
        Self { source: source.to_owned(), tokens }
    }

    fn matches(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        let (mut pending, mut visited) = (vec![(0usize, 0usize)], BTreeSet::new());
        while let Some((mut tok, mut pos)) = pending.pop() {
            if !visited.insert((tok, pos)) { continue; }
            loop {
                let Some(next) = self.tokens.get(tok) else {
                    if pos == chars.len() { return true; }
                    break;
                };
                let value = chars.get(pos).copied();
                match next {
                    GlobToken::Star => {
                        tok += 1;
                        while let Some(GlobToken::Any | GlobToken::Star) = self.tokens.get(tok) {
                            if matches!(self.tokens[tok], GlobToken::Any) {
                                if chars.get(pos).is_none_or(|&c| c == FILTER_DIR_SEPARATOR) { break; }
                                pos += 1;
                            }
                            tok += 1;
                        }
                        if matches!(self.tokens.get(tok), Some(GlobToken::Any | GlobToken::Star)) { break; }
                        if tok == self.tokens.len() {
                            if !chars[pos..].contains(&FILTER_DIR_SEPARATOR) { return true; }
                            break;
                        }
                        pending.extend((pos..chars.len()).rev().map(|at| (tok, at)));
                        break;
                    }
                    GlobToken::Any if value.is_some_and(|c| c != FILTER_DIR_SEPARATOR) => {}
                    GlobToken::Literal(exp) if value.is_some_and(|c| fold_char(c) == fold_char(*exp)) => {}
                    GlobToken::Class { inverted, ranges } if value.is_some_and(|c| {
                        c != FILTER_DIR_SEPARATOR && (ranges.iter().any(|(a, b)| {
                            let fc = fold_char(c);
                            fc >= fold_char(*a) && fc <= fold_char(*b)
                        }) != *inverted)
                    }) => {}
                    _ => break,
                }
                tok += 1;
                pos += 1;
            }
        }
        false
    }
}

fn fold_char(value: char) -> char {
    if cfg!(windows) { crate::unicode_normalization::simple_letter_lowercase(value) } else { value }
}

fn class_char(chars: &[char], index: &mut usize) -> Option<(char, bool)> {
    let ch = *chars.get(*index)?;
    *index += 1;
    if ch == '\\' && cfg!(unix) {
        let next = *chars.get(*index)?;
        *index += 1;
        Some((next, true))
    } else {
        Some((ch, false))
    }
}

fn parse_class(chars: &[char], index: &mut usize) -> GlobToken {
    let inverted = chars.get(*index).is_some_and(|c| matches!(c, '!' | '^'));
    *index += usize::from(inverted);
    let mut ranges = Vec::new();
    let Some((mut first, _)) = class_char(chars, index) else { return GlobToken::Invalid; };
    loop {
        let Some((mut next, mut escaped)) = class_char(chars, index) else { return GlobToken::Invalid; };
        let mut last = first;
        if next == '-' && !escaped && chars.get(*index) != Some(&']') {
            let Some((end, end_esc)) = class_char(chars, index) else { return GlobToken::Invalid; };
            last = end;
            let Some(v) = chars.get(*index).copied() else { return GlobToken::Invalid; };
            *index += 1;
            next = v;
            escaped = end_esc;
        }
        ranges.push((first, last));
        if next == ']' && !escaped { return GlobToken::Class { inverted, ranges }; }
        first = next;
    }
}
