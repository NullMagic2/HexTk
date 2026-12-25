//! XML arena parser and GMarkup rich-text parser.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::collections::BTreeMap;

pub(crate) const MAX_XML_BYTES: usize = 1_048_576;
pub(crate) const MAX_XML_NODES: usize = 16_384;
pub(crate) const MAX_XML_DEPTH: usize = 128;

pub(crate) type XmlError = ToolkitError;

pub(crate) enum XmlContent { Text(std::ops::Range<usize>), Child(usize) }

pub(crate) struct Node {
    pub(crate) name: String,
    pub(crate) attributes: BTreeMap<String, String>,
    pub(crate) text: String,
    pub(crate) children: Vec<usize>,
    pub(crate) content: Vec<XmlContent>,
}

impl Node {
    fn new(name: String, attributes: BTreeMap<String, String>) -> Self {
        Self { name, attributes, text: String::new(), children: Vec::new(), content: Vec::new() }
    }
}

pub(crate) struct Xml {
    pub(crate) nodes: Vec<Node>,
    pub(crate) root: usize,
}

fn xml_space(c: char) -> bool { matches!(c, ' ' | '\t' | '\n' | '\r') }
fn xml_char(c: char) -> bool { matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}') }
fn xml_err(offset: usize, reason: &'static str) -> XmlError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("xml: xml (offset={offset:?}, reason={reason:?})"))
}
fn limit_err(what: &'static str) -> XmlError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Overflow, format!("xml: limit: {what}"))
}

struct Parser<'a> { namespaces: bool, markup: bool, input: &'a str, cursor: usize, nodes: Vec<Node> }

impl Xml {
    pub(crate) fn parse_markup(input: &str) -> Result<Self, XmlError> {
        if input.len() > MAX_XML_BYTES { return Err(limit_err("markup bytes")); }
        let mut p = Parser { namespaces: false, markup: true, input: input.strip_prefix('\u{feff}').unwrap_or(input), cursor: 0, nodes: Vec::new() };
        let mut stack: Vec<usize> = Vec::new();
        let mut root = None;
        loop {
            if p.rest().is_empty() {
                if !stack.is_empty() || root.is_none() { return Err(p.error("missing or unterminated markup root")); }
                return Ok(Self { nodes: p.nodes, root: root.unwrap() });
            }
            if stack.is_empty() { p.spaces(); if p.rest().is_empty() { continue; } }
            if p.markup_passthrough()? { continue; }
            if p.rest().starts_with("</") {
                p.cursor += 2;
                let name = p.name()?;
                p.spaces();
                p.expect(">")?;
                let top = stack.pop().ok_or_else(|| p.error("mismatched closing name"))?;
                if p.nodes[top].name != name { return Err(p.error("mismatched closing name")); }
            } else if p.rest().starts_with('<') {
                if stack.len() == MAX_XML_DEPTH { return Err(limit_err("markup depth")); }
                if p.nodes.len() == MAX_XML_NODES { return Err(limit_err("markup nodes")); }
                if stack.is_empty() && root.is_some() { return Err(p.error("second markup root")); }
                p.cursor += 1;
                let name = p.name()?;
                let attrs = p.attribute_list(">")?;
                let self_close = p.rest().starts_with("/>");
                p.expect(if self_close { "/>" } else { ">" })?;
                let idx = p.nodes.len();
                if let Some(&par) = stack.last() {
                    p.nodes[par].children.push(idx);
                    p.nodes[par].content.push(XmlContent::Child(idx));
                } else { root = Some(idx); }
                p.nodes.push(Node::new(name, attrs));
                if !self_close { stack.push(idx); }
            } else {
                let Some(&par) = stack.last() else { return Err(p.error("text outside markup root")); };
                let start = p.cursor;
                p.cursor += p.rest().find('<').unwrap_or(p.rest().len());
                let text = decode(&p.input[start..p.cursor], false, start, true)?;
                let node = &mut p.nodes[par];
                let s = node.text.len();
                node.text.push_str(&text);
                node.content.push(XmlContent::Text(s..node.text.len()));
            }
        }
    }

    pub(crate) fn parse_namespaced(input: &str) -> Result<Self, XmlError> {
        if input.len() > MAX_XML_BYTES { return Err(limit_err("UI bytes")); }
        if input.chars().any(|c| !xml_char(c)) { return Err(xml_err(0, "invalid XML character")); }
        let norm = input.strip_prefix('\u{feff}').unwrap_or(input).replace("\r\n", "\n").replace('\r', "\n");
        let mut p = Parser { namespaces: true, markup: false, input: &norm, cursor: 0, nodes: Vec::new() };
        if p.rest().starts_with("<?xml") { p.declaration()?; }
        p.misc()?;
        let root = p.element(0)?;
        p.misc()?;
        if !p.rest().is_empty() { return Err(p.error("trailing content or second root")); }
        Ok(Self { nodes: p.nodes, root })
    }
}

impl Parser<'_> {
    fn rest(&self) -> &str { &self.input[self.cursor..] }
    fn error(&self, reason: &'static str) -> XmlError { xml_err(self.cursor, reason) }

    fn spaces(&mut self) -> bool {
        let s = self.cursor;
        while self.rest().chars().next().is_some_and(xml_space) { self.cursor += 1; }
        self.cursor != s
    }

    fn expect(&mut self, t: &str) -> Result<(), XmlError> {
        if !self.rest().starts_with(t) { return Err(self.error("unexpected XML token")); }
        self.cursor += t.len();
        Ok(())
    }

    fn name(&mut self) -> Result<String, XmlError> {
        let start = self.cursor;
        let first = self.rest().bytes().next().ok_or_else(|| self.error("missing XML name"))?;
        if !(first.is_ascii_alphabetic() || first == b'_') { return Err(self.error("unsupported or invalid XML name")); }
        self.cursor += 1;
        while self.rest().bytes().next().is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') || (self.namespaces && b == b':')) {
            self.cursor += 1;
        }
        let name = &self.input[start..self.cursor];
        if self.namespaces && (name.ends_with(':') || name.bytes().filter(|&b| b == b':').count() > 1
            || name.split_once(':').is_some_and(|(_, l)| !l.bytes().next().is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')))
        {
            return Err(self.error("invalid qualified XML name"));
        }
        Ok(name.to_owned())
    }

    fn quoted(&mut self) -> Result<String, XmlError> {
        let q = self.rest().chars().next().ok_or_else(|| self.error("missing attribute quote"))?;
        if q != '\'' && q != '"' { return Err(self.error("attribute value must be quoted")); }
        self.cursor += 1;
        let start = self.cursor;
        let end = self.rest().find(q).ok_or_else(|| self.error("unterminated attribute"))?;
        if !self.markup && self.rest()[..end].contains('<') { return Err(self.error("raw less-than in attribute")); }
        self.cursor += end;
        let val = decode(&self.input[start..self.cursor], true, start, self.markup)?;
        self.cursor += 1;
        Ok(val)
    }

    fn attribute_list(&mut self, end: &str) -> Result<BTreeMap<String, String>, XmlError> {
        let mut vals = BTreeMap::new();
        loop {
            let sep = self.spaces();
            if self.rest().starts_with(end) || self.rest().starts_with("/>") { return Ok(vals); }
            if !sep && !self.markup { return Err(self.error("attribute needs whitespace")); }
            let name = self.name()?;
            self.spaces(); self.expect("=")?; self.spaces();
            let val = self.quoted()?;
            if vals.insert(name, val).is_some() { return Err(self.error("duplicate attribute")); }
        }
    }

    fn declaration(&mut self) -> Result<(), XmlError> {
        let start = self.cursor;
        self.expect("<?xml")?;
        if !self.spaces() || self.name()? != "version" { return Err(self.error("XML declaration starts with version")); }
        self.spaces(); self.expect("=")?; self.spaces();
        if self.quoted()? != "1.0" { return Err(self.error("XML version must be 1.0")); }
        let (mut enc, mut sa) = (false, false);
        loop {
            let sep = self.spaces();
            if self.rest().starts_with("?>") { self.cursor += 2; break; }
            if !sep { return Err(self.error("declaration attribute needs whitespace")); }
            let name = self.name()?;
            self.spaces(); self.expect("=")?; self.spaces();
            let val = self.quoted()?;
            match name.as_str() {
                "encoding" if !enc && !sa && val.eq_ignore_ascii_case("UTF-8") => enc = true,
                "standalone" if !sa && (val == "yes" || val == "no") => sa = true,
                _ => return Err(self.error("unsupported XML declaration")),
            }
        }
        if self.input[start..self.cursor].contains('&') { return Err(self.error("character references in declaration")); }
        Ok(())
    }

    fn comment(&mut self) -> Result<(), XmlError> {
        self.expect("<!--")?;
        let end = self.rest().find("-->").ok_or_else(|| self.error("unterminated comment"))?;
        if self.rest()[..end].contains("--") || self.rest()[..end].ends_with('-') { return Err(self.error("invalid comment")); }
        self.cursor += end + 3;
        Ok(())
    }

    fn misc(&mut self) -> Result<(), XmlError> {
        loop {
            self.spaces();
            if self.rest().starts_with("<!--") { self.comment()?; } else { return Ok(()); }
        }
    }

    fn element(&mut self, depth: usize) -> Result<usize, XmlError> {
        if depth == MAX_XML_DEPTH { return Err(limit_err("XML depth")); }
        if self.nodes.len() == MAX_XML_NODES { return Err(limit_err("XML nodes")); }
        self.expect("<")?;
        let name = self.name()?;
        let attrs = self.attribute_list(">")?;
        let idx = self.nodes.len();
        self.nodes.push(Node::new(name, attrs));
        if self.rest().starts_with("/>") { self.cursor += 2; return Ok(idx); }
        self.expect(">")?;
        loop {
            if self.rest().is_empty() { return Err(self.error("unterminated element")); }
            if self.rest().starts_with("</") {
                self.cursor += 2;
                let closing = self.name()?;
                self.spaces(); self.expect(">")?;
                if closing != self.nodes[idx].name { return Err(self.error("mismatched closing name")); }
                return Ok(idx);
            } else if self.rest().starts_with("<!--") {
                self.comment()?;
            } else if self.rest().starts_with("<![CDATA[") {
                self.cursor += 9;
                let end = self.rest().find("]]>").ok_or_else(|| self.error("unterminated CDATA"))?;
                let content = self.rest()[..end].to_owned();
                self.cursor += end + 3;
                self.append(idx, &content);
            } else if self.rest().starts_with('<') {
                let child = self.element(depth + 1)?;
                self.nodes[idx].children.push(child);
                self.nodes[idx].content.push(XmlContent::Child(child));
            } else {
                let start = self.cursor;
                let end = self.rest().find('<').unwrap_or(self.rest().len());
                if self.rest()[..end].contains("]]>") { return Err(self.error("CDATA terminator in text")); }
                self.cursor += end;
                let content = decode(&self.input[start..self.cursor], false, start, false)?;
                self.append(idx, &content);
            }
        }
    }

    fn append(&mut self, idx: usize, val: &str) {
        let node = &mut self.nodes[idx];
        let start = node.text.len();
        node.text.push_str(val);
        let end = node.text.len();
        if let Some(XmlContent::Text(prev)) = node.content.last_mut() && prev.end == start { prev.end = end; return; }
        node.content.push(XmlContent::Text(start..end));
    }

    fn markup_passthrough(&mut self) -> Result<bool, XmlError> {
        for (open, close) in [("<!--", "-->"), ("<?", "?>"), ("<![CDATA[", "]]>")] {
            if self.rest().starts_with(open) {
                self.cursor += open.len();
                let end = self.rest().find(close).ok_or_else(|| self.error("unterminated markup passthrough"))?;
                if self.rest()[..end].contains('\0') { return Err(self.error("NUL in markup passthrough")); }
                self.cursor += end + close.len();
                return Ok(true);
            }
        }
        if !self.rest().starts_with("<!DOCTYPE") { return Ok(false); }
        self.cursor += 9;
        let mut bal = 1usize;
        while let Some(c) = self.rest().chars().next() {
            if c == '\0' { return Err(self.error("NUL in markup declaration")); }
            self.cursor += c.len_utf8();
            if c == '<' { bal += 1; } else if c == '>' { bal -= 1; if bal == 0 { return Ok(true); } }
        }
        Err(self.error("unterminated markup declaration"))
    }
}

fn decode(input: &str, attr: bool, offset: usize, markup: bool) -> Result<String, XmlError> {
    let mut out = String::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let ch = input[i..].chars().next().unwrap();
        let decoded = if ch == '&' {
            let tail = &input[i + 1..];
            let len = tail.find(';').ok_or_else(|| xml_err(offset + i, "unterminated entity"))?;
            let ent = &tail[..len];
            i += len + 2;
            match ent {
                "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'',
                _ => ent.strip_prefix('#').and_then(|num| {
                    let (radix, mut d) = num.strip_prefix('x').map_or((10, num), |h| (16, h));
                    let mut neg = false;
                    if markup {
                        d = d.trim_start_matches(|c: char| matches!(c, ' ' | '\t'..='\r'));
                        if let Some(r) = d.strip_prefix('-') { neg = true; d = r; } else { d = d.strip_prefix('+').unwrap_or(d); }
                        if radix == 16 { d = d.strip_prefix("0x").or_else(|| d.strip_prefix("0X")).unwrap_or(d); }
                    }
                    if d.is_empty() || !d.bytes().all(|b| char::from(b).is_digit(radix)) { return None; }
                    if markup {
                        let m = u64::from_str_radix(d, radix).ok()?;
                        u32::try_from(if neg { m.wrapping_neg() } else { m }).ok()
                    } else { u32::from_str_radix(d, radix).ok() }
                })
                .and_then(char::from_u32)
                .filter(|&c| xml_char(c) || (markup && matches!(c, '\u{1}'..='\u{1f}')))
                .ok_or_else(|| xml_err(offset + i, "unknown entity or invalid character reference"))?,
            }
        } else {
            if ch == '\0' { return Err(xml_err(offset + i, "NUL in markup")); }
            i += ch.len_utf8();
            if ch == '\r' && input.as_bytes().get(i) == Some(&b'\n') { i += 1; }
            if attr && xml_space(ch) { ' ' } else if ch == '\r' { '\n' } else { ch }
        };
        out.push(decoded);
    }
    Ok(out)
}
