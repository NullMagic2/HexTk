//! Module: hex_toolkit.fontconfig
//! Purpose: Read fontconfig XML configs into family substitution rules, font folders, and language samples.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const MAX_CONFIG_BYTES: u64 = 4 * 1024 * 1024;
const MAX_CONFIG_FILES: usize = 512;
const MAX_INCLUDE_DEPTH: usize = 16;
const MAX_XML_DEPTH: usize = 64;
const MAX_XML_NODES: usize = 200_000;
const MAX_RULES: usize = 16_384;
const MAX_PATTERN_VALUES: usize = 1024;
pub(crate) const DEFAULT_LANGUAGE: &str = "en";
pub(crate) const EMOJI_LANGUAGE: &str = "und-zsye";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FontBinding { Weak, Strong }

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FontPatternFamily { pub name: String, pub binding: FontBinding }

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct FontPattern { pub families: Vec<FontPatternFamily>, pub languages: Vec<String> }

impl FontPattern {
    pub fn new(families: &[&str], language: &str) -> Self {
        Self {
            families: families.iter().map(|&n| FontPatternFamily { name: n.to_owned(), binding: FontBinding::Strong }).collect(),
            languages: vec![language.to_owned()],
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)] enum Property { Family, Language }
#[derive(Clone, Copy, Eq, PartialEq)] enum Qualifier { Any, All, First, NotFirst }
#[derive(Clone, Copy, Eq, PartialEq)] enum Comparison { Equal, NotEqual, Contains, NotContains }
#[derive(Clone, Copy, Eq, PartialEq)] enum EditMode { Assign, AssignReplace, Prepend, PrependFirst, Append, AppendLast, Delete, DeleteAll }
#[derive(Clone, Copy, Eq, PartialEq)] enum EditBinding { Weak, Strong, Same }

#[derive(Clone)] struct RuleTest { property: Property, qualifier: Qualifier, comparison: Comparison, values: Vec<String> }
#[derive(Clone)] struct RuleEdit { property: Property, mode: EditMode, binding: EditBinding, values: Vec<String> }
#[derive(Clone)] struct Rule { tests: Vec<RuleTest>, edits: Vec<RuleEdit> }
#[derive(Clone)] enum Selection { Glob(String), Family(String) }

#[derive(Clone, Default)]
pub(crate) struct FontConfig {
    canonical: Vec<PathBuf>,
    directories: Vec<PathBuf>,
    rules: Vec<Rule>,
    accepted: Vec<Selection>,
    rejected: Vec<Selection>,
}

impl FontConfig {
    pub fn system() -> Option<&'static Self> {
        static SYSTEM: OnceLock<Option<FontConfig>> = OnceLock::new();
        SYSTEM.get_or_init(|| Self::load(&default_config_file())).as_ref()
    }

    pub fn load(path: &Path) -> Option<Self> {
        let mut config = Self::default();
        let root = read_document(path)?;
        config.canonical.push(std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned()));
        config.load_element(&root, path, 0);
        Some(config)
    }

    pub fn directories(&self) -> &[PathBuf] { &self.directories }

    pub fn rejects(&self, file: &Path, families: &[String]) -> bool {
        let matches = |sel: &Selection| match sel {
            Selection::Glob(glob) => glob_matches(glob, &file.to_string_lossy()),
            Selection::Family(fam) => families.iter().any(|n| same_family(n, fam)),
        };
        self.rejected.iter().any(matches) && !self.accepted.iter().any(matches)
    }

    pub fn substitute(&self, mut pattern: FontPattern) -> FontPattern {
        for rule in &self.rules { apply_rule(rule, &mut pattern); }
        pattern
    }

    fn load_path(&mut self, path: &Path, depth: usize) {
        if depth > MAX_INCLUDE_DEPTH || self.canonical.len() >= MAX_CONFIG_FILES { return; }
        if path.is_dir() {
            let Ok(entries) = std::fs::read_dir(path) else { return };
            let mut files: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path()))
                .filter(|f| f.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(".conf")))
                .collect();
            files.sort();
            for file in files { self.load_path(&file, depth + 1); }
            return;
        }
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        if self.canonical.contains(&canonical) { return; }
        let Some(root) = read_document(path) else { return };
        self.canonical.push(canonical);
        self.load_element(&root, path, depth);
    }

    fn load_element(&mut self, root: &XmlElement, file: &Path, depth: usize) {
        for el in root.elements() {
            match el.name.as_str() {
                "dir" => {
                    let dir = resolve_path(&el.text(), el, file, true);
                    if !self.directories.contains(&dir) { self.directories.push(dir); }
                }
                "include" => {
                    let target = resolve_path(&el.text(), el, file, false);
                    self.load_path(&target, depth + 1);
                }
                "alias" => self.rules.extend(alias_rules(el)),
                "match" => self.rules.extend(match_rule(el)),
                "selectfont" => self.load_selections(el),
                _ => {}
            }
            self.rules.truncate(MAX_RULES);
        }
    }

    fn load_selections(&mut self, element: &XmlElement) {
        for list in element.elements() {
            let target = match list.name.as_str() {
                "acceptfont" => &mut self.accepted,
                "rejectfont" => &mut self.rejected,
                _ => continue,
            };
            for item in list.elements() {
                match item.name.as_str() {
                    "glob" => target.push(Selection::Glob(item.text())),
                    "pattern" => target.extend(
                        item.elements().filter(|e| e.name == "patelt" && e.attribute("name") == Some("family"))
                            .flat_map(XmlElement::strings).map(Selection::Family),
                    ),
                    _ => {}
                }
            }
        }
    }
}

fn default_config_file() -> PathBuf {
    let dirs: Vec<PathBuf> = std::env::var("FONTCONFIG_PATH").ok()
        .map(|v| v.split(':').filter(|e| !e.is_empty()).map(PathBuf::from).collect())
        .unwrap_or_default();
    if let Some(file) = std::env::var_os("FONTCONFIG_FILE").filter(|v| !v.is_empty()).map(PathBuf::from) {
        if file.is_absolute() { return file; }
        if let Some(dir) = dirs.first() { return dir.join(file); }
    }
    dirs.into_iter().map(|d| d.join("fonts.conf")).find(|f| f.is_file())
        .unwrap_or_else(|| PathBuf::from("/etc/fonts/fonts.conf"))
}

fn resolve_path(text: &str, element: &XmlElement, file: &Path, is_data: bool) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if element.attribute("prefix") == Some("xdg") {
        let (var, fb) = if is_data { ("XDG_DATA_HOME", ".local/share") } else { ("XDG_CONFIG_HOME", ".config") };
        return std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
            .or_else(|| home.map(|h| h.join(fb))).unwrap_or_default().join(text);
    }
    if let Some(rest) = text.strip_prefix('~') { return home.unwrap_or_default().join(rest.trim_start_matches('/')); }
    let path = PathBuf::from(text);
    if path.is_absolute() { path } else { file.parent().map_or(path.clone(), |p| p.join(&path)) }
}

fn read_document(path: &Path) -> Option<XmlElement> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES { return None; }
    parse_xml(&std::fs::read_to_string(path).ok()?).filter(|root| root.name == "fontconfig")
}

fn alias_rules(element: &XmlElement) -> Vec<Rule> {
    let binding = edit_binding(element.attribute("binding"));
    let mut edits = Vec::new();
    for (name, mode) in [("prefer", EditMode::Prepend), ("accept", EditMode::Append), ("default", EditMode::AppendLast)] {
        for list in element.elements().filter(|c| c.name == name) {
            let values = family_texts(list);
            if !values.is_empty() { edits.push(RuleEdit { property: Property::Family, mode, binding, values }); }
        }
    }
    if edits.is_empty() { return Vec::new(); }
    family_texts(element).into_iter().map(|family| Rule {
        tests: vec![RuleTest { property: Property::Family, qualifier: Qualifier::Any, comparison: Comparison::Equal, values: vec![family] }],
        edits: edits.clone(),
    }).collect()
}

fn family_texts(el: &XmlElement) -> Vec<String> {
    el.elements().filter(|c| c.name == "family").map(XmlElement::text).filter(|t| !t.is_empty()).collect()
}

fn match_rule(element: &XmlElement) -> Option<Rule> {
    if element.attribute("target").is_some_and(|t| t != "pattern") { return None; }
    let mut rule = Rule { tests: Vec::new(), edits: Vec::new() };
    for child in element.elements() {
        match child.name.as_str() {
            "test" => {
                if child.attribute("target").is_some_and(|t| t != "pattern") { return None; }
                let property = parse_property(child.attribute("name"))?;
                let values = child.strings();
                if values.is_empty() || child.elements().count() != values.len() { return None; }
                let qualifier = match child.attribute("qual").unwrap_or("any") {
                    "any" => Qualifier::Any, "all" => Qualifier::All, "first" => Qualifier::First, "not_first" => Qualifier::NotFirst, _ => return None,
                };
                let comparison = match child.attribute("compare").unwrap_or("eq") {
                    "eq" => Comparison::Equal, "not_eq" => Comparison::NotEqual, "contains" => Comparison::Contains, "not_contains" => Comparison::NotContains, _ => return None,
                };
                rule.tests.push(RuleTest { property, qualifier, comparison, values });
            }
            "edit" => {
                let Some(property) = parse_property(child.attribute("name")) else { continue };
                let values = child.strings();
                if child.elements().count() != values.len() { continue; }
                let mode = match child.attribute("mode").unwrap_or("assign") {
                    "assign" => EditMode::Assign, "assign_replace" => EditMode::AssignReplace,
                    "prepend" => EditMode::Prepend, "prepend_first" => EditMode::PrependFirst,
                    "append" => EditMode::Append, "append_last" => EditMode::AppendLast,
                    "delete" => EditMode::Delete, "delete_all" => EditMode::DeleteAll,
                    _ => continue,
                };
                rule.edits.push(RuleEdit { property, mode, binding: edit_binding(child.attribute("binding")), values });
            }
            _ => {}
        }
    }
    (!rule.edits.is_empty()).then_some(rule)
}

fn parse_property(name: Option<&str>) -> Option<Property> {
    match name? { "family" => Some(Property::Family), "lang" => Some(Property::Language), _ => None }
}
fn edit_binding(binding: Option<&str>) -> EditBinding {
    match binding { Some("strong") => EditBinding::Strong, Some("same") => EditBinding::Same, _ => EditBinding::Weak }
}
fn lang_primary(tag: &str) -> String {
    let lower = tag.to_ascii_lowercase().replace('_', "-");
    lower.split('-').next().unwrap_or_default().to_owned()
}

fn value_matches(property: Property, comparison: Comparison, value: &str, wanted: &str) -> bool {
    let equal = match property {
        Property::Family => same_family(value, wanted),
        Property::Language => lang_primary(value) == lang_primary(wanted),
    };
    let contains = match property {
        Property::Family => comparable_family(value).contains(&comparable_family(wanted)),
        Property::Language => equal,
    };
    match comparison {
        Comparison::Equal => equal, Comparison::NotEqual => !equal,
        Comparison::Contains => contains, Comparison::NotContains => !contains,
    }
}

fn evaluate_test(test: &RuleTest, pattern: &FontPattern) -> Option<Option<usize>> {
    let values: Vec<&str> = match test.property {
        Property::Family => pattern.families.iter().map(|f| f.name.as_str()).collect(),
        Property::Language => pattern.languages.iter().map(String::as_str).collect(),
    };
    if values.is_empty() { return (test.qualifier == Qualifier::All).then_some(None); }
    let holds = |v: &str| test.values.iter().any(|w| value_matches(test.property, test.comparison, v, w));
    match test.qualifier {
        Qualifier::Any => values.iter().position(|v| holds(v)).map(Some),
        Qualifier::All => values.iter().all(|v| holds(v)).then_some(Some(0)),
        Qualifier::First => holds(values[0]).then_some(Some(0)),
        Qualifier::NotFirst => values.iter().skip(1).position(|v| holds(v)).map(|p| Some(p + 1)),
    }
}

fn apply_rule(rule: &Rule, pattern: &mut FontPattern) {
    let mut matched = [None, None];
    for test in &rule.tests {
        let Some(pos) = evaluate_test(test, pattern) else { return };
        if matched[test.property as usize].is_none() { matched[test.property as usize] = pos; }
    }
    for edit in &rule.edits {
        let slot = edit.property as usize;
        matched[slot] = match edit.property {
            Property::Family => {
                let binding = match edit.binding {
                    EditBinding::Weak => FontBinding::Weak,
                    EditBinding::Strong => FontBinding::Strong,
                    EditBinding::Same => matched[slot].and_then(|p| pattern.families.get(p)).map_or(FontBinding::Weak, |f| f.binding),
                };
                let vals = edit.values.iter().map(|n| FontPatternFamily { name: n.clone(), binding }).collect();
                edit_values(&mut pattern.families, edit.mode, matched[slot], vals)
            }
            Property::Language => edit_values(&mut pattern.languages, edit.mode, matched[slot], edit.values.clone()),
        };
    }
}

fn edit_values<T>(list: &mut Vec<T>, mode: EditMode, matched: Option<usize>, values: Vec<T>) -> Option<usize> {
    let count = values.len();
    let result = match (mode, matched) {
        (EditMode::Assign, Some(p)) => { list.splice(p..=p, values); Some(p) }
        (EditMode::Assign | EditMode::AssignReplace, _) => { *list = values; None }
        (EditMode::Prepend, Some(p)) => { list.splice(p..p, values); Some(p + count) }
        (EditMode::Prepend | EditMode::PrependFirst, _) => { list.splice(0..0, values); matched.map(|p| p + count) }
        (EditMode::Append, Some(p)) => { list.splice(p + 1..p + 1, values); Some(p) }
        (EditMode::Append | EditMode::AppendLast, _) => { list.extend(values); matched }
        (EditMode::Delete, Some(p)) => { list.remove(p); None }
        (EditMode::Delete | EditMode::DeleteAll, _) => { list.clear(); None }
    };
    list.truncate(MAX_PATTERN_VALUES);
    result.filter(|&p| p < list.len())
}

fn family_chars(name: &str) -> impl Iterator<Item = char> + '_ { name.chars().filter(|&c| c != ' ').flat_map(char::to_lowercase) }
fn same_family(a: &str, b: &str) -> bool { family_chars(a).eq(family_chars(b)) }
pub(crate) fn comparable_family(name: &str) -> String { family_chars(name).collect() }

fn glob_matches(glob: &str, text: &str) -> bool {
    let (glob, text): (Vec<char>, Vec<char>) = (glob.chars().collect(), text.chars().collect());
    let (mut g, mut t, mut star) = (0, 0, None);
    while t < text.len() {
        if g < glob.len() && (glob[g] == '?' || glob[g] == text[t]) { g += 1; t += 1; }
        else if g < glob.len() && glob[g] == '*' { star = Some((g, t)); g += 1; }
        else if let Some((sg, st)) = star { g = sg + 1; t = st + 1; star = Some((sg, st + 1)); }
        else { return false; }
    }
    glob[g..].iter().all(|&c| c == '*')
}

pub(crate) fn default_language() -> String {
    let locale = ["FC_LANG", "LC_ALL", "LC_CTYPE", "LANG"].iter()
        .find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty())).unwrap_or_default();
    let tag = locale.split(['.', '@', ':']).next().unwrap_or_default().replace('_', "-").to_ascii_lowercase();
    if tag.is_empty() || tag == "c" || tag == "posix" { DEFAULT_LANGUAGE.to_owned() } else { tag }
}

const SCRIPT_SAMPLE_LANGUAGES: &[([u8; 4], &str)] = &[
    (*b"Arab", "ar"), (*b"Armn", "hy"), (*b"Beng", "bn"), (*b"Cher", "chr"), (*b"Copt", "cop"), (*b"Cyrl", "ru"),
    (*b"Deva", "hi"), (*b"Ethi", "am"), (*b"Geor", "ka"), (*b"Grek", "el"), (*b"Gujr", "gu"), (*b"Guru", "pa"),
    (*b"Hang", "ko"), (*b"Hani", "zh-cn"), (*b"Hebr", "he"), (*b"Hira", "ja"), (*b"Kana", "ja"), (*b"Khmr", "km"),
    (*b"Knda", "kn"), (*b"Laoo", "lo"), (*b"Latn", "en"), (*b"Mlym", "ml"), (*b"Mong", "mn"), (*b"Mymr", "my"),
    (*b"Orya", "or"), (*b"Sinh", "si"), (*b"Syrc", "syr"), (*b"Taml", "ta"), (*b"Telu", "te"), (*b"Thaa", "dv"),
    (*b"Thai", "th"), (*b"Tibt", "bo"),
];
const LANGUAGE_EXTRA_SCRIPTS: &[(&str, [u8; 4])] = &[("ja", *b"Hani"), ("ko", *b"Hani"), ("zh", *b"Hani")];

pub(crate) fn derived_language(language: &str, script: [u8; 4]) -> String {
    if matches!(&script, b"Zyyy" | b"Zinh" | b"Zzzz") { return language.to_owned(); }
    let primary = language.split('-').next().unwrap_or_default();
    let sample = SCRIPT_SAMPLE_LANGUAGES.iter().find(|(t, _)| *t == script).map(|(_, s)| *s);
    let includes = sample.is_some_and(|s| s.split('-').next() == Some(primary))
        || LANGUAGE_EXTRA_SCRIPTS.iter().any(|(e, t)| *e == primary && *t == script)
        || (script == *b"Latn" && !SCRIPT_SAMPLE_LANGUAGES.iter().any(|(t, s)| *t != *b"Latn" && s.split('-').next() == Some(primary)));
    if includes { language.to_owned() } else { sample.map_or_else(|| language.to_owned(), str::to_owned) }
}

pub(crate) struct LanguageSample { pub characters: &'static [char], pub color: bool }

const LANGUAGE_SAMPLES: &[(&str, LanguageSample)] = &[
    ("und-zsye", LanguageSample { characters: &['\u{1F600}', '\u{1F44D}', '\u{2764}'], color: true }),
    ("ja", LanguageSample { characters: &['\u{3042}', '\u{30A2}', '\u{65E5}', '\u{672C}'], color: false }),
    ("ko", LanguageSample { characters: &['\u{AC00}', '\u{D55C}'], color: false }),
    ("zh-cn", LanguageSample { characters: &['\u{4E2D}', '\u{6C49}', '\u{8FD9}'], color: false }),
    ("zh-tw", LanguageSample { characters: &['\u{4E2D}', '\u{6F22}', '\u{9019}'], color: false }),
    ("ar", LanguageSample { characters: &['\u{0627}', '\u{0628}', '\u{0644}'], color: false }),
    ("he", LanguageSample { characters: &['\u{05D0}', '\u{05D1}', '\u{05E9}'], color: false }),
    ("ru", LanguageSample { characters: &['\u{0430}', '\u{044F}', '\u{0416}'], color: false }),
    ("el", LanguageSample { characters: &['\u{03B1}', '\u{03C9}', '\u{0391}'], color: false }),
    ("th", LanguageSample { characters: &['\u{0E01}', '\u{0E2D}'], color: false }),
    ("hi", LanguageSample { characters: &['\u{0915}', '\u{0928}', '\u{093F}'], color: false }),
    ("en", LanguageSample { characters: &['a', 'z', 'A', 'Z'], color: false }),
];

pub(crate) fn language_sample(language: &str) -> Option<&'static LanguageSample> {
    let tag = language.to_ascii_lowercase().replace('_', "-");
    let primary = tag.split('-').next().unwrap_or_default();
    LANGUAGE_SAMPLES.iter().find(|(k, _)| *k == tag)
        .or_else(|| LANGUAGE_SAMPLES.iter().find(|(k, _)| k.split('-').next() == Some(primary)))
        .map(|(_, s)| s)
}

#[derive(Default)] struct XmlElement { name: String, attributes: Vec<(String, String)>, children: Vec<XmlNode> }
enum XmlNode { Element(XmlElement), Text(String) }

impl XmlElement {
    fn elements(&self) -> impl Iterator<Item = &XmlElement> {
        self.children.iter().filter_map(|c| match c { XmlNode::Element(e) => Some(e), XmlNode::Text(_) => None })
    }
    fn attribute(&self, name: &str) -> Option<&str> { self.attributes.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()) }
    fn text(&self) -> String {
        let mut out = String::new();
        for c in &self.children { if let XmlNode::Text(part) = c { out.push_str(part); } }
        out.trim().to_owned()
    }
    fn strings(&self) -> Vec<String> { self.elements().filter(|e| e.name == "string").map(XmlElement::text).collect() }
}

fn parse_xml(input: &str) -> Option<XmlElement> {
    let (mut stack, mut rest, mut nodes) = (vec![XmlElement::default()], input, 0usize);
    while !rest.is_empty() {
        nodes += 1;
        if nodes > MAX_XML_NODES { return None; }
        let Some(open) = rest.find('<') else {
            if !rest.is_empty() { stack.last_mut()?.children.push(XmlNode::Text(decode_entities(rest)?)); }
            break;
        };
        if open > 0 { stack.last_mut()?.children.push(XmlNode::Text(decode_entities(&rest[..open])?)); }
        rest = &rest[open..];
        if let Some(after) = rest.strip_prefix("<!--") { rest = &after[after.find("-->")? + 3..]; }
        else if let Some(after) = rest.strip_prefix("<![CDATA[") {
            let end = after.find("]]>")?;
            stack.last_mut()?.children.push(XmlNode::Text(after[..end].to_owned()));
            rest = &after[end + 3..];
        } else if rest.starts_with("<?") { rest = &rest[rest.find("?>")? + 2..]; }
        else if rest.starts_with("<!") { rest = &rest[declaration_end(rest)?..]; }
        else if let Some(after) = rest.strip_prefix("</") {
            let end = after.find('>')?;
            let el = stack.pop()?;
            if el.name != after[..end].trim() || stack.is_empty() { return None; }
            stack.last_mut()?.children.push(XmlNode::Element(el));
            rest = &after[end + 1..];
        } else {
            let (el, closed, used) = start_tag(&rest[1..])?;
            rest = &rest[1 + used..];
            if closed { stack.last_mut()?.children.push(XmlNode::Element(el)); }
            else { if stack.len() > MAX_XML_DEPTH { return None; } stack.push(el); }
        }
    }
    if stack.len() != 1 { return None; }
    let mut roots = stack.pop()?.children.into_iter().filter_map(|c| match c { XmlNode::Element(e) => Some(e), XmlNode::Text(_) => None });
    let root = roots.next()?;
    roots.next().is_none().then_some(root)
}

fn declaration_end(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (i, ch) in text.char_indices() {
        match ch { '[' => depth += 1, ']' => depth = depth.checked_sub(1)?, '>' if depth == 0 => return Some(i + 1), _ => {} }
    }
    None
}

fn start_tag(text: &str) -> Option<(XmlElement, bool, usize)> {
    let name_end = text.find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
    let mut el = XmlElement { name: text[..name_end].to_owned(), ..XmlElement::default() };
    if el.name.is_empty() { return None; }
    let mut rest = &text[name_end..];
    loop {
        let trimmed = rest.trim_start();
        if let Some(after) = trimmed.strip_prefix("/>") { return Some((el, true, text.len() - after.len())); }
        if let Some(after) = trimmed.strip_prefix('>') { return Some((el, false, text.len() - after.len())); }
        let eq = trimmed.find('=')?;
        let (key, val) = (trimmed[..eq].trim().to_owned(), trimmed[eq + 1..].trim_start());
        let quote = val.chars().next().filter(|&q| q == '"' || q == '\'')?;
        let close = val[1..].find(quote)?;
        el.attributes.push((key, decode_entities(&val[1..1 + close])?));
        rest = &val[close + 2..];
    }
}

fn decode_entities(text: &str) -> Option<String> {
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let end = rest[start..].find(';')? + start;
        let entity = &rest[start + 1..end];
        let ch = match entity {
            "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'',
            _ => {
                let num = entity.strip_prefix('#')?;
                let val = match num.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => num.parse().ok()?,
                };
                char::from_u32(val)?
            }
        };
        out.push(ch);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
}
