//! Module: hex_toolkit.system_fonts
//! Purpose: Index installed font files and serve the default font map and text services.

use crate::font::{
    FONT_NAME_ID_FAMILY, FONT_NAME_ID_SUBFAMILY, FONT_NAME_ID_TYPOGRAPHIC_FAMILY,
    FONT_NAME_ID_TYPOGRAPHIC_SUBFAMILY, Font, FontCoverage, FontFaceProbe, FontNameLanguage, FontNameRecord,
};
use crate::font_chooser::{FontFace, FontMap, style_distance};
use crate::fontconfig::{
    EMOJI_LANGUAGE, FontBinding, FontConfig, FontPattern, LanguageSample, comparable_family,
    default_language, derived_language, language_sample,
};
use crate::text_attributes::{TextFontDescription, TextFontStretch, TextFontStyle};
use crate::text_run::{MissingGlyphPolicy, TextFallbackSource, TextFontFallback, TextShapingConfig};
use crate::widget::LabelRenderServices;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

pub(crate) const DEFAULT_SANS_FAMILY: &str = "sans-serif";
const FONT_FILE_EXTENSIONS: [&str; 4] = ["ttf", "otf", "ttc", "otc"];
const MAX_FONT_DIRECTORY_DEPTH: usize = 8;
const MAX_INDEXED_FONT_FILES: usize = 16_384;
const MAX_FALLBACK_ORDERS: usize = 64;

struct GenericFamily { aliases: &'static [&'static str], preferred: &'static [&'static str] }

#[cfg(not(target_os = "windows"))]
const GENERIC_FAMILIES: [GenericFamily; 3] = [
    GenericFamily {
        aliases: &[DEFAULT_SANS_FAMILY, "sans", "system-ui"],
        preferred: &["DejaVu Sans", "Bitstream Vera Sans", "Verdana", "Arial", "Albany AMT", "Luxi Sans",
            "Nimbus Sans L", "Nimbus Sans", "Helvetica", "Lucida Sans Unicode", "Noto Sans", "Liberation Sans", "FreeSans"],
    },
    GenericFamily {
        aliases: &["serif"],
        preferred: &["DejaVu Serif", "Bitstream Vera Serif", "Times New Roman", "Thorndale AMT", "Luxi Serif",
            "Nimbus Roman No9 L", "Nimbus Roman", "Times", "Noto Serif", "Liberation Serif", "FreeSerif"],
    },
    GenericFamily {
        aliases: &["monospace", "mono"],
        preferred: &["DejaVu Sans Mono", "Bitstream Vera Sans Mono", "Inconsolata", "Andale Mono", "Courier New",
            "Cumberland AMT", "Luxi Mono", "Nimbus Mono L", "Nimbus Mono", "Nimbus Mono PS", "Courier",
            "Noto Sans Mono", "Liberation Mono", "FreeMono"],
    },
];

#[cfg(target_os = "windows")]
const GENERIC_FAMILIES: [GenericFamily; 3] = [
    GenericFamily {
        aliases: &[DEFAULT_SANS_FAMILY, "sans", "system-ui"],
        preferred: crate::win32::fonts::WINDOWS_SANS_PREFERRED,
    },
    GenericFamily {
        aliases: &["serif"],
        preferred: crate::win32::fonts::WINDOWS_SERIF_PREFERRED,
    },
    GenericFamily {
        aliases: &["monospace", "mono"],
        preferred: crate::win32::fonts::WINDOWS_MONO_PREFERRED,
    },
];

struct InstalledFace {
    path: PathBuf,
    index: u32,
    color: bool,
    families: Vec<String>,
    description: TextFontDescription,
    name: String,
    variation_axes: Vec<([u8; 4], f64)>,
    loaded: OnceLock<Option<FontFace>>,
    coverage: OnceLock<Option<FontCoverage>>,
}

impl InstalledFace {
    fn coverage(&self) -> Option<&FontCoverage> {
        self.coverage.get_or_init(|| FontFaceProbe::read_coverage(&mut std::fs::File::open(&self.path).ok()?, self.index).ok()).as_ref()
    }
    fn covers(&self, ch: char) -> bool { self.coverage().is_some_and(|c| c.contains(ch)) && self.face().is_some() }
    fn supports(&self, sample: &LanguageSample) -> bool {
        (!sample.color || self.color) && self.coverage().is_some_and(|c| sample.characters.iter().all(|&ch| c.contains(ch)))
    }
    fn face(&self) -> Option<&FontFace> {
        self.loaded.get_or_init(|| {
            let font = Font::from_bytes_at_index_variation(
                std::fs::read(&self.path).ok()?.into(),
                self.index,
                &self.variation_axes,
            ).ok()?;
            FontFace::new(Arc::new(font), self.description.clone(), &self.name).ok()
        }).as_ref()
    }
}

struct InstalledFamily { name: String, faces: Vec<usize> }
struct SortedFaces { faces: Vec<usize>, strong: usize }
struct FallbackOrder { primary: Arc<Font>, language: String, sorted: SortedFaces, decisions: HashMap<char, Option<usize>> }

pub struct SystemFontIndex {
    faces: Vec<InstalledFace>,
    by_family: HashMap<String, Vec<usize>>,
    config: Option<&'static FontConfig>,
    language: String,
    generic: Vec<Option<String>>,
    families: OnceLock<Vec<InstalledFamily>>,
    fallback: Mutex<Vec<FallbackOrder>>,
}

impl SystemFontIndex {
    pub fn installed() -> &'static Self {
        static INDEX: OnceLock<SystemFontIndex> = OnceLock::new();
        INDEX.get_or_init(|| Self::scan_with(FontConfig::system()))
    }

    fn scan_with(config: Option<&'static FontConfig>) -> Self {
        let directories = match config.map(FontConfig::directories) {
            Some(dirs) if !dirs.is_empty() => dirs.to_vec(),
            _ => font_directories(),
        };
        let mut files = Vec::new();
        for dir in directories { collect_font_files(&dir, 0, &mut files); }
        #[cfg(target_os = "windows")]
        for reg_path in crate::win32::fonts::windows_registry_font_paths() {
            if files.len() >= MAX_INDEXED_FONT_FILES { break; }
            if reg_path.extension().and_then(|e| e.to_str()).is_some_and(|e| FONT_FILE_EXTENSIONS.iter().any(|k| k.eq_ignore_ascii_case(e))) {
                let key = reg_path.to_string_lossy().to_ascii_lowercase();
                if !files.iter().any(|p| p.to_string_lossy().to_ascii_lowercase() == key) {
                    files.push(reg_path);
                }
            }
        }
        let mut faces = Vec::new();
        for path in files {
            let Ok(mut file) = std::fs::File::open(&path) else { continue };
            let Ok(probes) = FontFaceProbe::read_all(&mut file) else { continue };
            faces.extend(probes.into_iter().flat_map(|p| installed_face(&path, p))
                .filter(|f| config.is_none_or(|cfg| !cfg.rejects(&path, &f.families))));
        }
        let mut by_family: HashMap<String, Vec<usize>> = HashMap::new();
        for (idx, face) in faces.iter().enumerate() {
            for name in &face.families {
                let m = by_family.entry(comparable_family(name)).or_default();
                if m.last() != Some(&idx) { m.push(idx); }
            }
        }
        #[cfg(target_os = "windows")]
        let language = crate::win32::fonts::windows_default_language().unwrap_or_else(default_language);
        #[cfg(not(target_os = "windows"))]
        let language = default_language();
        let mut index = Self {
            faces, by_family, config, language,
            generic: Vec::new(), families: OnceLock::new(), fallback: Mutex::new(Vec::new()),
        };
        for generic in &GENERIC_FAMILIES {
            let chosen = index.choose_generic(generic);
            index.generic.push(chosen);
        }
        index
    }

    fn family_faces(&self, name: &str) -> impl Iterator<Item = &FontFace> {
        self.by_family.get(&comparable_family(name)).into_iter().flatten().filter_map(|&i| self.faces[i].face())
    }

    fn pick_face(&self, order: &SortedFaces, language: &str, pred: impl Fn(&InstalledFace) -> bool) -> Option<usize> {
        let sample = language_sample(language);
        let (strong, rest) = order.faces.split_at(order.strong);
        strong.iter().find(|&&i| pred(&self.faces[i]))
            .or_else(|| sample.and_then(|s| rest.iter().find(|&&i| pred(&self.faces[i]) && self.faces[i].supports(s))))
            .or_else(|| rest.iter().find(|&&i| pred(&self.faces[i])))
            .copied()
    }

    fn choose_generic(&self, generic: &GenericFamily) -> Option<String> {
        if let Some(config) = self.config {
            let order = self.configured_order(config, generic.aliases[0], &self.language, None);
            if let Some(face) = self.pick_face(&order, &self.language, |f| f.face().is_some()) {
                return self.faces[face].description.family.clone();
            }
        }
        if let Some(&family) = generic.preferred.iter().find(|&&f| self.family_faces(f).next().is_some()) {
            return Some(family.to_owned());
        }
        if !std::ptr::eq(generic, &GENERIC_FAMILIES[0]) { return self.generic.first().cloned().flatten(); }
        self.faces.iter().find(|f| f.face().is_some()).and_then(|f| f.description.family.clone())
    }

    pub(crate) fn generic_family(&self, requested: &str) -> Option<String> {
        GENERIC_FAMILIES.iter().zip(&self.generic)
            .find(|(g, _)| g.aliases.iter().any(|a| a.eq_ignore_ascii_case(requested)))
            .and_then(|(_, chosen)| chosen.clone())
    }

    pub(crate) fn face_font(&self, face: usize) -> Option<Arc<Font>> { Some(self.faces.get(face)?.face()?.font()) }

    fn families(&self) -> &[InstalledFamily] {
        self.families.get_or_init(|| {
            let (mut families, mut positions): (Vec<InstalledFamily>, HashMap<String, usize>) = (Vec::new(), HashMap::new());
            for (idx, face) in self.faces.iter().enumerate() {
                let Some(name) = face.description.family.as_deref() else { continue };
                let pos = *positions.entry(name.to_ascii_lowercase()).or_insert_with(|| {
                    families.push(InstalledFamily { name: name.to_owned(), faces: Vec::new() });
                    families.len() - 1
                });
                families[pos].faces.push(idx);
            }
            families
        })
    }

    pub fn covering_font(&self, primary: &Arc<Font>, ch: char) -> Option<Arc<Font>> {
        let language = if self.config.is_some() {
            let script = crate::text_layout::text_script_runs(ch.encode_utf8(&mut [0; 4])).first().map_or(*b"Zyyy", |r| r.script);
            derived_language(&self.language, script)
        } else { String::new() };
        self.face_font(self.decide(primary, &language, ch)?)
    }

    pub(crate) fn emoji_font(&self, primary: &Arc<Font>, ch: char) -> Option<Arc<Font>> {
        if self.config.is_some() {
            let font = self.face_font(self.decide(primary, EMOJI_LANGUAGE, ch)?)?;
            return (!Arc::ptr_eq(&font, primary)).then_some(font);
        }
        #[cfg(target_os = "windows")]
        {
            let idx = self.faces.iter().position(|f| f.color && f.covers(ch))?;
            let font = self.face_font(idx)?;
            return (!Arc::ptr_eq(&font, primary)).then_some(font);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (primary, ch);
            None
        }
    }

    fn decide(&self, primary: &Arc<Font>, language: &str, ch: char) -> Option<usize> {
        let mut orders = self.fallback.lock().unwrap_or_else(PoisonError::into_inner);
        let pos = match orders.iter().position(|o| Arc::ptr_eq(&o.primary, primary) && o.language == language) {
            Some(pos) => pos,
            None => {
                if orders.len() >= MAX_FALLBACK_ORDERS { orders.remove(0); }
                let desc = self.primary_description(primary);
                let sorted = match self.config {
                    Some(cfg) => self.configured_order(cfg, desc.family.as_deref().unwrap_or(DEFAULT_SANS_FAMILY), language, Some(&desc)),
                    None => { let faces = self.fallback_order(&desc); SortedFaces { strong: faces.len(), faces } }
                };
                orders.push(FallbackOrder { primary: primary.clone(), language: language.to_owned(), sorted, decisions: HashMap::new() });
                orders.len() - 1
            }
        };
        let order = &mut orders[pos];
        *order.decisions.entry(ch).or_insert_with(|| self.pick_face(&order.sorted, language, |f| f.covers(ch)))
    }

    fn configured_order(&self, config: &FontConfig, family: &str, language: &str, description: Option<&TextFontDescription>) -> SortedFaces {
        let pattern = config.substitute(FontPattern::new(&[family], language));
        let mut positions: HashMap<String, [usize; 2]> = HashMap::new();
        for (pos, val) in pattern.families.iter().enumerate() {
            let slot = usize::from(val.binding == FontBinding::Weak);
            let entry = positions.entry(comparable_family(&val.name)).or_insert([usize::MAX; 2]);
            entry[slot] = entry[slot].min(pos);
        }
        let families = self.families();
        let mut ranked: Vec<(usize, usize, usize)> = families.iter().enumerate().map(|(idx, fam)| {
            let mut best = [usize::MAX; 2];
            for &face in &fam.faces {
                for name in &self.faces[face].families {
                    if let Some(found) = positions.get(&comparable_family(name)) {
                        best = [best[0].min(found[0]), best[1].min(found[1])];
                    }
                }
            }
            (best[0], best[1], idx)
        }).collect();
        ranked.sort_unstable();
        let default = TextFontDescription::default();
        let desc = description.unwrap_or(&default);
        let (mut faces, mut strong) = (Vec::with_capacity(ranked.len()), 0);
        for (strong_pos, _, idx) in ranked {
            if let Some(face) = families[idx].faces.iter().copied().min_by_key(|&f| (style_distance(&self.faces[f].description, desc), f)) {
                faces.push(face);
                strong += usize::from(strong_pos != usize::MAX);
            }
        }
        SortedFaces { faces, strong }
    }

    fn primary_description(&self, primary: &Arc<Font>) -> TextFontDescription {
        if let Some(face) = self.faces.iter().find(|f| f.loaded.get().and_then(Option::as_ref).is_some_and(|l| Arc::ptr_eq(&l.font(), primary))) {
            return face.description.clone();
        }
        let records = primary.name_records().unwrap_or_default();
        TextFontDescription {
            family: english_name(&records, FONT_NAME_ID_TYPOGRAPHIC_FAMILY).or_else(|| english_name(&records, FONT_NAME_ID_FAMILY)),
            ..TextFontDescription::default()
        }
    }

    fn fallback_order(&self, desc: &TextFontDescription) -> Vec<usize> {
        let families = self.families();
        let primary = desc.family.as_deref().unwrap_or(DEFAULT_SANS_FAMILY);
        let class = generic_class(primary);
        let preferred = GENERIC_FAMILIES[class].preferred.iter().filter_map(|n| families.iter().position(|f| f.name.eq_ignore_ascii_case(n)));
        #[cfg(target_os = "windows")]
        let extra = crate::win32::fonts::WINDOWS_FALLBACK_PREFERRED.iter().filter_map(|n| families.iter().position(|f| f.name.eq_ignore_ascii_case(n)));
        #[cfg(not(target_os = "windows"))]
        let extra = std::iter::empty::<usize>();
        let same_class = (0..families.len()).filter(|&i| generic_class(&families[i].name) == class);
        let (mut seen, mut order) = (vec![false; families.len()], Vec::with_capacity(families.len()));
        for idx in preferred.chain(same_class).chain(extra).chain(0..families.len()) {
            let fam = &families[idx];
            if std::mem::replace(&mut seen[idx], true) || fam.name.eq_ignore_ascii_case(primary) { continue; }
            order.extend(fam.faces.iter().copied().min_by_key(|&f| (style_distance(&self.faces[f].description, desc), f)));
        }
        order
    }

    pub fn resolve(&self, description: &TextFontDescription) -> Option<FontFace> {
        FontMap::validate_map_description(description).ok()?;
        for requested in description.family.as_deref()?.split(',') {
            let requested = requested.trim_matches(|c: char| c.is_ascii_whitespace() || c == '\u{b}');
            let resolved = GENERIC_FAMILIES.iter().zip(&self.generic)
                .find(|(g, _)| g.aliases.iter().any(|a| a.eq_ignore_ascii_case(requested)))
                .map(|(_, chosen)| chosen.as_deref())
                .unwrap_or(Some(requested));
            let Some(family) = resolved else { continue };
            if let Some(face) = self.family_faces(family).min_by_key(|f| f.style_distance(description)) {
                return Some(face.clone());
            }
        }
        None
    }

    fn default_faces(&'static self) -> Vec<FontFace> {
        let Some(Some(family)) = self.generic.first() else { return Vec::new() };
        let loaded: Vec<_> = self.family_faces(family).cloned().collect();
        let mut faces = loaded.clone();
        for &alias in GENERIC_FAMILIES[0].aliases {
            for face in &loaded {
                let desc = TextFontDescription { family: Some(alias.to_owned()), ..face.description() };
                faces.extend(FontFace::new(face.font(), desc, face.name()).ok());
            }
        }
        let Some(substitute) = loaded.first().map(FontFace::font) else { return faces };
        let mut others: Vec<&InstalledFamily> = self.families().iter().filter(|o| !o.name.eq_ignore_ascii_case(family)).collect();
        others.sort_by_cached_key(|o| o.name.to_lowercase());
        for other in others {
            for &idx in &other.faces {
                let inst = &self.faces[idx];
                faces.extend(FontFace::installed(self, idx, substitute.clone(), inst.description.clone(), &inst.name).ok());
            }
        }
        faces
    }
}

pub fn default_font_map() -> FontMap {
    static MAP: OnceLock<FontMap> = OnceLock::new();
    MAP.get_or_init(|| { let idx = SystemFontIndex::installed(); FontMap::with_installed(idx.default_faces(), idx) }).clone()
}

pub(crate) fn default_text_services() -> Arc<LabelRenderServices> {
    static SERVICES: OnceLock<Arc<LabelRenderServices>> = OnceLock::new();
    SERVICES.get_or_init(|| Arc::new(LabelRenderServices {
        missing_glyphs: MissingGlyphPolicy::Notdef,
        ..LabelRenderServices::new(TextShapingConfig { fallback: Some(installed_fallback()), ..TextShapingConfig::new(*b"Latn") })
    })).clone()
}

fn font_directories() -> Vec<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        return crate::win32::fonts::windows_font_directories();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let mut dirs = Vec::new();
        match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            Some(data) => dirs.push(PathBuf::from(data).join("fonts")),
            None => dirs.extend(home.iter().map(|h| h.join(".local/share/fonts"))),
        }
        let system = std::env::var("XDG_DATA_DIRS").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
        dirs.extend(system.split(':').filter(|e| !e.is_empty()).map(|e| Path::new(e).join("fonts")));
        dirs.extend(home.map(|h| h.join(".fonts")));
        let mut unique = Vec::with_capacity(dirs.len());
        for dir in dirs { if !unique.contains(&dir) { unique.push(dir); } }
        unique
    }
}

fn collect_font_files(dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if depth > MAX_FONT_DIRECTORY_DEPTH || files.len() >= MAX_INDEXED_FONT_FILES { return; }
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    paths.sort();
    for path in paths {
        if files.len() >= MAX_INDEXED_FONT_FILES { return; }
        if path.is_dir() { collect_font_files(&path, depth + 1, files); }
        else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| FONT_FILE_EXTENSIONS.iter().any(|k| k.eq_ignore_ascii_case(e))) {
            files.push(path);
        }
    }
}

fn installed_face(path: &Path, probe: FontFaceProbe) -> Vec<InstalledFace> {
    let Some(family) = english_name(&probe.names, FONT_NAME_ID_TYPOGRAPHIC_FAMILY).or_else(|| english_name(&probe.names, FONT_NAME_ID_FAMILY)) else {
        return Vec::new();
    };
    let name = english_name(&probe.names, FONT_NAME_ID_TYPOGRAPHIC_SUBFAMILY)
        .or_else(|| english_name(&probe.names, FONT_NAME_ID_SUBFAMILY)).unwrap_or_else(|| "Regular".to_owned());
    let mut families = vec![family.clone()];
    for rec in &probe.names {
        if matches!(rec.name_id, FONT_NAME_ID_FAMILY | FONT_NAME_ID_TYPOGRAPHIC_FAMILY) {
            if let Some(text) = rec.text.as_deref().filter(|t| !t.is_empty() && !families.iter().any(|k| k.eq_ignore_ascii_case(t))) {
                families.push(text.to_owned());
            }
        }
    }
    let sel = probe.selection.unwrap_or(0);
    let style = if sel & 1 != 0 { TextFontStyle::Italic } else if sel & (1 << 9) != 0 { TextFontStyle::Oblique } else { TextFontStyle::Normal };
    let stretch = width_stretch(probe.width_class);
    if probe.variable {
        let Some((min_w, _def_w, max_w)) = probe.weight_range else {
            return Vec::new();
        };
        const WEIGHT_INSTANCES: [(u16, &str); 6] = [
            (300, "Light"),
            (400, "Regular"),
            (500, "Medium"),
            (600, "SemiBold"),
            (700, "Bold"),
            (800, "ExtraBold"),
        ];
        let mut out = Vec::new();
        for (w, label) in WEIGHT_INSTANCES {
            if w < min_w || w > max_w {
                continue;
            }
            let sub = if style == TextFontStyle::Italic { format!("{label} Italic") } else { label.to_owned() };
            out.push(InstalledFace {
                path: path.to_owned(), index: probe.index, color: probe.color,
                families: families.clone(), name: sub,
                description: TextFontDescription {
                    family: Some(family.clone()), style, weight: i32::from(w),
                    stretch, ..TextFontDescription::default()
                },
                variation_axes: vec![(*b"wght", f64::from(w))],
                loaded: OnceLock::new(), coverage: OnceLock::new(),
            });
        }
        return out;
    }
    let weight = probe.weight_class.filter(|w| (1..=1000).contains(w)).unwrap_or(400);
    vec![InstalledFace {
        path: path.to_owned(), index: probe.index, color: probe.color, families, name,
        description: TextFontDescription {
            family: Some(family), style, weight: i32::from(weight),
            stretch, ..TextFontDescription::default()
        },
        variation_axes: Vec::new(),
        loaded: OnceLock::new(), coverage: OnceLock::new(),
    }]
}

fn generic_class(family: &str) -> usize {
    if let Some(class) = GENERIC_FAMILIES.iter().position(|g| g.aliases.iter().chain(g.preferred).any(|n| n.eq_ignore_ascii_case(family))) {
        return class;
    }
    let lower = family.to_ascii_lowercase();
    if lower.contains("mono") { 2 } else if lower.contains("serif") && !lower.contains("sans") { 1 } else { 0 }
}

pub(crate) fn installed_fallback() -> TextFontFallback {
    static FALLBACK: OnceLock<TextFontFallback> = OnceLock::new();
    FALLBACK.get_or_init(|| TextFontFallback(Arc::new(InstalledFallback))).clone()
}

struct InstalledFallback;
impl TextFallbackSource for InstalledFallback {
    fn covering_font(&self, primary: &Arc<Font>, ch: char) -> Option<Arc<Font>> { SystemFontIndex::installed().covering_font(primary, ch) }
    fn emoji_font(&self, primary: &Arc<Font>, ch: char) -> Option<Arc<Font>> { SystemFontIndex::installed().emoji_font(primary, ch) }
}

fn width_stretch(width_class: Option<u16>) -> TextFontStretch {
    use TextFontStretch::*;
    const STRETCHES: [TextFontStretch; 9] = [UltraCondensed, ExtraCondensed, Condensed, SemiCondensed, Normal, SemiExpanded, Expanded, ExtraExpanded, UltraExpanded];
    width_class.and_then(|c| STRETCHES.get(usize::from(c).checked_sub(1)?)).copied().unwrap_or(Normal)
}

fn english_name(records: &[FontNameRecord], name_id: u16) -> Option<String> {
    let named = records.iter().filter(|r| r.name_id == name_id && r.text.as_deref().is_some_and(|t| !t.is_empty()));
    named.clone()
        .find(|r| matches!((r.platform, &r.language), (3, FontNameLanguage::Platform(0x0409)) | (1, FontNameLanguage::Platform(0))))
        .or_else(|| named.clone().next())
        .and_then(|r| r.text.clone())
}
