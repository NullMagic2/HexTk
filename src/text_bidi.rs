//! Module: hex_toolkit::text_bidi
//! Purpose: Resolve Unicode paragraphs and retain visual run provenance.
//! Created: 2026-10-28
//! Architecture: Unicode16 UAX9 rev50 P2–I2 and L1/L2; Pango layout base hint stays separate.
//! Normative property data follows reference/Unicode-License.txt.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::ops::Range;

const MAX_EXPLICIT_LEVEL: u8 = 125;
const MAX_BRACKET_DEPTH: usize = 63;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BidiClass {
    L, R, Al, En, Es, Et, An, Cs, Nsm, Bn, B, S, Ws, On,
    Lre, Lro, Rle, Rlo, Pdf, Lri, Rli, Fsi, Pdi,
}

impl BidiClass {
    pub(crate) fn strong_direction(self) -> Option<TextBidiDirection> {
        match self {
            Self::L => Some(TextBidiDirection::LeftToRight),
            Self::R | Self::Al => Some(TextBidiDirection::RightToLeft),
            _ => None,
        }
    }
    fn isolate(self) -> bool { matches!(self, Self::Lri | Self::Rli | Self::Fsi) }
    fn removed(self) -> bool { matches!(self, Self::Lre | Self::Lro | Self::Rle | Self::Rlo | Self::Pdf | Self::Bn) }
    fn neutral(self) -> bool { matches!(self, Self::B | Self::S | Self::Ws | Self::On | Self::Lri | Self::Rli | Self::Fsi | Self::Pdi) }
    fn resettable(self) -> bool { self.removed() || self.isolate() || matches!(self, Self::Ws | Self::Pdi) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextBidiDirection { LeftToRight, RightToLeft }

impl TextBidiDirection {
    fn level(self) -> u8 { u8::from(self == Self::RightToLeft) }
    fn class(self) -> BidiClass { if self == Self::LeftToRight { BidiClass::L } else { BidiClass::R } }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TextBidiRun {
    pub scalars: Range<usize>,
    pub bytes: Range<usize>,
    pub level: u8,
}

impl TextBidiRun {
    pub fn direction(&self) -> TextBidiDirection { direction(self.level) }
}

// Removed X9 formatting characters have no resolved level; visual runs do not reverse bytes.
pub(crate) struct TextBidiParagraph {
    text: String,
    scalar_bytes: Vec<usize>,
    classes: Vec<BidiClass>,
    levels: Vec<Option<u8>>,
    paragraph_level: u8,
}

#[derive(Clone, Copy)]
struct Status { level: u8, override_class: Option<BidiClass>, isolate: bool }

struct LevelRun { indices: Vec<usize>, next: Option<usize>, predecessor: bool }

fn direction(level: u8) -> TextBidiDirection {
    if level % 2 == 0 { TextBidiDirection::LeftToRight } else { TextBidiDirection::RightToLeft }
}

pub(crate) fn bidi_class(character: char) -> BidiClass {
    let scalar = u32::from(character);
    let idx = BIDI_CLASS_RANGES.partition_point(|r| r.1 < scalar);
    BIDI_CLASS_RANGES.get(idx).filter(|r| r.0 <= scalar).map_or(BidiClass::L, |r| r.2)
}

fn bracket(character: char) -> Option<(u32, bool)> {
    let scalar = u32::from(character);
    BIDI_BRACKETS.binary_search_by_key(&scalar, |e| e.0).ok().map(|i| (BIDI_BRACKETS[i].1, BIDI_BRACKETS[i].2))
}

fn canonical_bracket(scalar: u32) -> u32 {
    match scalar { 0x2329 => 0x3008, 0x232a => 0x3009, _ => scalar }
}

fn matching_isolates(classes: &[BidiClass]) -> Vec<Option<usize>> {
    let mut matches = vec![None; classes.len()];
    let mut stack = Vec::new();
    for (i, class) in classes.iter().enumerate() {
        if class.isolate() {
            stack.push(i);
        } else if *class == BidiClass::Pdi {
            if let Some(open) = stack.pop() {
                matches[open] = Some(i);
                matches[i] = Some(open);
            }
        }
    }
    matches
}

// Pango's layout hint includes explicit embeddings/overrides as strong input and scans isolates.
pub(crate) fn layout_base_direction(text: &str) -> Option<TextBidiDirection> {
    text.chars().take_while(|&c| c != '\0').find_map(|c| match bidi_class(c) {
        BidiClass::L | BidiClass::Lre | BidiClass::Lro => Some(TextBidiDirection::LeftToRight),
        BidiClass::R | BidiClass::Al | BidiClass::Rle | BidiClass::Rlo => Some(TextBidiDirection::RightToLeft),
        _ => None,
    })
}

fn first_strong(
    classes: &[BidiClass],
    matches: &[Option<usize>],
    range: Range<usize>,
    fallback: TextBidiDirection,
) -> TextBidiDirection {
    let mut pos = range.start;
    while pos < range.end {
        if classes[pos].isolate() {
            pos = matches[pos].map_or(range.end, |close| close + 1);
            continue;
        }
        if let Some(dir) = classes[pos].strong_direction() {
            return dir;
        }
        pos += 1;
    }
    fallback
}

impl TextBidiParagraph {
    pub fn resolve(text: &str, base: Option<TextBidiDirection>) -> Result<Self, ToolkitError> {
        Self::resolve_with_fallback(text, base, TextBidiDirection::LeftToRight)
    }

    pub(crate) fn resolve_with_fallback(
        text: &str,
        base: Option<TextBidiDirection>,
        fallback: TextBidiDirection,
    ) -> Result<Self, ToolkitError> {
        Self::resolve_classes(text, base, fallback, false)
    }

    // Pango single paragraph mode: B separators stay in the paragraph as neutrals that L1 resets.
    pub(crate) fn resolve_single_paragraph(
        text: &str,
        base: Option<TextBidiDirection>,
        fallback: TextBidiDirection,
    ) -> Result<Self, ToolkitError> {
        Self::resolve_classes(text, base, fallback, true)
    }

    fn resolve_classes(
        text: &str,
        base: Option<TextBidiDirection>,
        fallback: TextBidiDirection,
        separators: bool,
    ) -> Result<Self, ToolkitError> {
        let (mut classes, mut scalar_bytes, mut characters) = (Vec::new(), Vec::new(), Vec::new());
        for (byte, ch) in text.char_indices() {
            let class = bidi_class(ch);
            if class == BidiClass::B && !separators {
                return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text bidi: paragraph separator"));
            }
            scalar_bytes.push(byte);
            characters.push(ch);
            classes.push(class);
        }
        scalar_bytes.push(text.len());
        let count = classes.len();
        let matches = matching_isolates(&classes);
        let paragraph_level = base.unwrap_or_else(|| first_strong(&classes, &matches, 0..count, fallback)).level();
        let mut resolved = classes.clone();
        let mut levels = vec![paragraph_level; count];
        resolve_explicit(&classes, &matches, paragraph_level, &mut resolved, &mut levels);
        resolve_sequences(&characters, &classes, &matches, paragraph_level, &mut resolved, &mut levels);
        let levels = levels.into_iter().zip(&classes).map(|(l, c)| (!c.removed()).then_some(l)).collect();
        Ok(Self { text: text.to_owned(), scalar_bytes, classes, levels, paragraph_level })
    }

    pub fn text(&self) -> &str { &self.text }
    pub fn classes(&self) -> &[BidiClass] { &self.classes }
    pub fn levels(&self) -> &[Option<u8>] { &self.levels }
    pub(crate) fn scalar_bytes(&self) -> &[usize] { &self.scalar_bytes }
    pub(crate) fn paragraph_direction(&self) -> TextBidiDirection { direction(self.paragraph_level) }

    // X9 removes controls only from ordering; retained BN joiners inherit their predecessor's level.
    pub(crate) fn shaping_levels(&self) -> Vec<u8> {
        let mut preceding = self.levels.iter().flatten().next().copied().unwrap_or(self.paragraph_level);
        self.levels.iter().map(|level| { preceding = level.unwrap_or(preceding); preceding }).collect()
    }

    // Applies L1 to this soft line, then L2 to surviving scalar indices.
    pub(crate) fn visual_runs(&self, line: Range<usize>) -> Result<Vec<TextBidiRun>, ToolkitError> {
        if line.start > line.end || line.end > self.classes.len() {
            return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text bidi: invalid range"));
        }
        let mut levels = self.levels[line.clone()].to_vec();
        let reset_before = |end: usize, levels: &mut [Option<u8>]| {
            let mut prior = end;
            while prior > line.start && self.classes[prior - 1].resettable() {
                prior -= 1;
                if levels[prior - line.start].is_some() {
                    levels[prior - line.start] = Some(self.paragraph_level);
                }
            }
        };
        for pos in line.clone() {
            if matches!(self.classes[pos], BidiClass::B | BidiClass::S) {
                levels[pos - line.start] = Some(self.paragraph_level);
                reset_before(pos, &mut levels);
            }
        }
        reset_before(line.end, &mut levels);
        let mut order: Vec<usize> = line.clone().filter(|i| levels[i - line.start].is_some()).collect();
        let maximum = levels.iter().flatten().copied().max().unwrap_or(self.paragraph_level);
        if let Some(minimum) = levels.iter().flatten().copied().filter(|l| l % 2 != 0).min() {
            for level in (minimum..=maximum).rev() {
                let mut pos = 0;
                while pos < order.len() {
                    if levels[order[pos] - line.start].unwrap() < level { pos += 1; continue; }
                    let start = pos;
                    while pos < order.len() && levels[order[pos] - line.start].unwrap() >= level { pos += 1; }
                    order[start..pos].reverse();
                }
            }
        }
        let mut runs: Vec<TextBidiRun> = Vec::new();
        for index in order {
            let level = levels[index - line.start].unwrap();
            if let Some(last) = runs.last_mut() {
                let adjoining = if level % 2 == 0 {
                    index >= last.scalars.end && self.classes[last.scalars.end..index].iter().all(|c| c.removed())
                } else {
                    index < last.scalars.start && self.classes[index + 1..last.scalars.start].iter().all(|c| c.removed())
                };
                if last.level == level && adjoining {
                    last.scalars = last.scalars.start.min(index)..last.scalars.end.max(index + 1);
                    last.bytes = self.scalar_bytes[last.scalars.start]..self.scalar_bytes[last.scalars.end];
                    continue;
                }
            }
            runs.push(TextBidiRun {
                scalars: index..index + 1,
                bytes: self.scalar_bytes[index]..self.scalar_bytes[index + 1],
                level,
            });
        }
        for run in &mut runs {
            let mut before = run.scalars.start;
            while before > line.start && self.classes[before - 1].removed() { before -= 1; }
            if before == line.start { run.scalars.start = before; }
            while run.scalars.end < line.end && self.classes[run.scalars.end].removed() { run.scalars.end += 1; }
            run.bytes = self.scalar_bytes[run.scalars.start]..self.scalar_bytes[run.scalars.end];
        }
        Ok(runs)
    }

    /// The paragraph as one line: logical runs of equal level after L1, covering every byte.
    pub(crate) fn logical_line_runs(&self) -> Vec<TextBidiRun> {
        let mut levels = self.shaping_levels();
        let reset_before = |end: usize, levels: &mut [u8]| {
            let mut prior = end;
            while prior > 0 && self.classes[prior - 1].resettable() {
                prior -= 1;
                levels[prior] = self.paragraph_level;
            }
        };
        for pos in 0..self.classes.len() {
            if matches!(self.classes[pos], BidiClass::B | BidiClass::S) {
                levels[pos] = self.paragraph_level;
                reset_before(pos, &mut levels);
            }
        }
        reset_before(self.classes.len(), &mut levels);
        let mut runs: Vec<TextBidiRun> = Vec::new();
        for (i, level) in levels.into_iter().enumerate() {
            match runs.last_mut() {
                Some(last) if last.level == level => {
                    last.scalars.end = i + 1;
                    last.bytes.end = self.scalar_bytes[i + 1];
                }
                _ => runs.push(TextBidiRun {
                    scalars: i..i + 1,
                    bytes: self.scalar_bytes[i]..self.scalar_bytes[i + 1],
                    level,
                }),
            }
        }
        runs
    }
}

fn resolve_explicit(
    original: &[BidiClass],
    matches: &[Option<usize>],
    base: u8,
    types: &mut [BidiClass],
    levels: &mut [u8],
) {
    use BidiClass::*;
    let mut stack = vec![Status { level: base, override_class: None, isolate: false }];
    let (mut overflow_isolates, mut overflow_embeddings, mut valid_isolates) = (0_usize, 0_usize, 0_usize);
    for (index, &original_class) in original.iter().enumerate() {
        let status = *stack.last().unwrap();
        levels[index] = status.level;
        let class = if original_class == Fsi {
            let range = index + 1..matches[index].unwrap_or(original.len());
            if first_strong(original, matches, range, TextBidiDirection::LeftToRight) == TextBidiDirection::RightToLeft {
                Rli
            } else {
                Lri
            }
        } else {
            original_class
        };
        match class {
            Rle | Lre | Rlo | Lro | Rli | Lri => {
                let isolate = class.isolate();
                if isolate { types[index] = status.override_class.unwrap_or(original_class); }
                let next = if matches!(class, Rle | Rlo | Rli) { (status.level + 1) | 1 } else { (status.level + 2) & !1 };
                if next <= MAX_EXPLICIT_LEVEL && overflow_isolates == 0 && overflow_embeddings == 0 {
                    if isolate { valid_isolates += 1; }
                    stack.push(Status {
                        level: next,
                        override_class: match class { Rlo => Some(R), Lro => Some(L), _ => None },
                        isolate,
                    });
                } else if isolate {
                    overflow_isolates += 1;
                } else if overflow_isolates == 0 {
                    overflow_embeddings += 1;
                }
            }
            Pdi => {
                if overflow_isolates != 0 {
                    overflow_isolates -= 1;
                } else if valid_isolates != 0 {
                    overflow_embeddings = 0;
                    while !stack.last().unwrap().isolate { stack.pop(); }
                    stack.pop();
                    valid_isolates -= 1;
                }
                let status = stack.last().unwrap();
                levels[index] = status.level;
                types[index] = status.override_class.unwrap_or(Pdi);
            }
            Pdf => if overflow_isolates == 0 {
                if overflow_embeddings != 0 { overflow_embeddings -= 1; }
                else if stack.len() > 1 && !stack.last().unwrap().isolate { stack.pop(); }
            },
            Bn => {}
            _ => types[index] = status.override_class.unwrap_or(class),
        }
    }
}

fn resolve_sequences(
    characters: &[char],
    original: &[BidiClass],
    matches: &[Option<usize>],
    base: u8,
    types: &mut [BidiClass],
    levels: &mut [u8],
) {
    let active: Vec<usize> = (0..original.len()).filter(|i| !original[*i].removed()).collect();
    let mut runs: Vec<LevelRun> = Vec::new();
    let mut run_for = vec![None; original.len()];
    for &index in &active {
        if runs.last().is_none_or(|run| levels[*run.indices.last().unwrap()] != levels[index]) {
            runs.push(LevelRun { indices: Vec::new(), next: None, predecessor: false });
        }
        let id = runs.len() - 1;
        runs[id].indices.push(index);
        run_for[index] = Some(id);
    }
    for id in 0..runs.len() {
        let last = *runs[id].indices.last().unwrap();
        if original[last].isolate() {
            if let Some(target) = matches[last].and_then(|close| run_for[close]) {
                runs[id].next = Some(target);
                runs[target].predecessor = true;
            }
        }
    }
    let before_weak = types.to_vec();
    let mut sequence = Vec::new();
    for start in 0..runs.len() {
        if runs[start].predecessor { continue; }
        sequence.clear();
        let mut current = Some(start);
        while let Some(id) = current {
            sequence.extend_from_slice(&runs[id].indices);
            current = runs[id].next;
        }
        let (first, last) = (sequence[0], *sequence.last().unwrap());
        let first_pos = active.binary_search(&first).unwrap();
        let last_pos = active.binary_search(&last).unwrap();
        let preceding = first_pos.checked_sub(1).map_or(base, |p| levels[active[p]]);
        let following = if original[last].isolate() { base } else { active.get(last_pos + 1).map_or(base, |i| levels[*i]) };
        let sos = direction(levels[first].max(preceding)).class();
        let eos = direction(levels[last].max(following)).class();
        let embedding = direction(levels[first]).class();
        resolve_weak(&sequence, types, sos, eos);
        resolve_brackets(&sequence, characters, &before_weak, types, sos, embedding);
        resolve_neutrals(&sequence, types, sos, eos, embedding);
    }
    for &index in &active {
        levels[index] += if levels[index] % 2 == 0 {
            match types[index] { BidiClass::R => 1, BidiClass::En | BidiClass::An => 2, _ => 0 }
        } else {
            u8::from(matches!(types[index], BidiClass::L | BidiClass::En | BidiClass::An))
        };
    }
}

fn resolve_weak(sequence: &[usize], types: &mut [BidiClass], sos: BidiClass, eos: BidiClass) {
    use BidiClass::*;
    let mut previous = sos;
    for &i in sequence {
        if types[i] == Nsm { types[i] = if previous.isolate() || previous == Pdi { On } else { previous }; }
        previous = types[i];
    }
    let mut strong = sos;
    for &i in sequence {
        if types[i] == En && strong == Al { types[i] = An; }
        if matches!(types[i], L | R | Al) { strong = types[i]; }
    }
    for &i in sequence { if types[i] == Al { types[i] = R; } }
    for pos in 1..sequence.len().saturating_sub(1) {
        let (l, m, r) = (types[sequence[pos - 1]], types[sequence[pos]], types[sequence[pos + 1]]);
        if m == Es && l == En && r == En || m == Cs && l == r && matches!(l, En | An) {
            types[sequence[pos]] = l;
        }
    }
    let mut pos = 0;
    while pos < sequence.len() {
        if types[sequence[pos]] != Et { pos += 1; continue; }
        let start = pos;
        while pos < sequence.len() && types[sequence[pos]] == Et { pos += 1; }
        let left = start.checked_sub(1).map_or(sos, |i| types[sequence[i]]);
        let right = sequence.get(pos).map_or(eos, |i| types[*i]);
        if left == En || right == En {
            for &i in &sequence[start..pos] { types[i] = En; }
        }
    }
    for &i in sequence { if matches!(types[i], Es | Et | Cs) { types[i] = On; } }
    strong = sos;
    for &i in sequence {
        if types[i] == En && strong == L { types[i] = L; }
        if matches!(types[i], L | R) { strong = types[i]; }
    }
}

fn neutral_strong(class: BidiClass) -> Option<BidiClass> {
    match class { BidiClass::L => Some(BidiClass::L), BidiClass::R | BidiClass::En | BidiClass::An => Some(BidiClass::R), _ => None }
}

fn resolve_brackets(
    sequence: &[usize],
    characters: &[char],
    original: &[BidiClass],
    types: &mut [BidiClass],
    sos: BidiClass,
    embedding: BidiClass,
) {
    let mut stack: Vec<(usize, u32)> = Vec::with_capacity(MAX_BRACKET_DEPTH);
    let mut pairs = Vec::new();
    for (pos, &i) in sequence.iter().enumerate() {
        if types[i] != BidiClass::On { continue; }
        let Some((pair, open)) = bracket(characters[i]) else { continue };
        if open {
            if stack.len() == MAX_BRACKET_DEPTH { pairs.clear(); break; }
            stack.push((pos, canonical_bracket(pair)));
        } else if let Some(slot) = stack.iter().rposition(|e| e.1 == canonical_bracket(u32::from(characters[i]))) {
            pairs.push((stack[slot].0, pos));
            stack.truncate(slot);
        }
    }
    pairs.sort_unstable_by_key(|p| p.0);
    for (open, close) in pairs {
        let (mut opposite, mut found_embedding) = (false, false);
        for &i in &sequence[open + 1..close] {
            if let Some(strong) = neutral_strong(types[i]) {
                if strong == embedding { found_embedding = true; break; }
                opposite = true;
            }
        }
        let resolved = if found_embedding {
            Some(embedding)
        } else if opposite {
            Some(sequence[..open].iter().rev().find_map(|i| neutral_strong(types[*i])).unwrap_or(sos))
        } else {
            None
        };
        if let Some(class) = resolved {
            for pos in [open, close] {
                types[sequence[pos]] = class;
                let mut next = pos + 1;
                while next < sequence.len() && original[sequence[next]] == BidiClass::Nsm {
                    types[sequence[next]] = class;
                    next += 1;
                }
            }
        }
    }
}

fn resolve_neutrals(sequence: &[usize], types: &mut [BidiClass], sos: BidiClass, eos: BidiClass, embedding: BidiClass) {
    let mut pos = 0;
    while pos < sequence.len() {
        if !types[sequence[pos]].neutral() { pos += 1; continue; }
        let start = pos;
        while pos < sequence.len() && types[sequence[pos]].neutral() { pos += 1; }
        let left = start.checked_sub(1).and_then(|i| neutral_strong(types[sequence[i]])).unwrap_or(sos);
        let right = sequence.get(pos).and_then(|i| neutral_strong(types[*i])).unwrap_or(eos);
        let resolved = if left == right { left } else { embedding };
        for &i in &sequence[start..pos] { types[i] = resolved; }
    }
}

// Unicode16 normative property data.
#[rustfmt::skip]
const BIDI_CLASS_RANGES: &[(u32, u32, BidiClass)] = {
    use BidiClass::*;
    &[
    (0x0,0x8,Bn), (0x9,0x9,S), (0xA,0xA,B), (0xB,0xB,S), (0xC,0xC,Ws), (0xD,0xD,B),
    (0xE,0x1B,Bn), (0x1C,0x1E,B), (0x1F,0x1F,S), (0x20,0x20,Ws), (0x21,0x22,On), (0x23,0x25,Et),
    (0x26,0x2A,On), (0x2B,0x2B,Es), (0x2C,0x2C,Cs), (0x2D,0x2D,Es), (0x2E,0x2F,Cs), (0x30,0x39,En),
    (0x3A,0x3A,Cs), (0x3B,0x40,On), (0x5B,0x60,On), (0x7B,0x7E,On), (0x7F,0x84,Bn), (0x85,0x85,B),
    (0x86,0x9F,Bn), (0xA0,0xA0,Cs), (0xA1,0xA1,On), (0xA2,0xA5,Et), (0xA6,0xA9,On), (0xAB,0xAC,On),
    (0xAD,0xAD,Bn), (0xAE,0xAF,On), (0xB0,0xB1,Et), (0xB2,0xB3,En), (0xB4,0xB4,On), (0xB6,0xB8,On),
    (0xB9,0xB9,En), (0xBB,0xBF,On), (0xD7,0xD7,On), (0xF7,0xF7,On), (0x2B9,0x2BA,On), (0x2C2,0x2CF,On),
    (0x2D2,0x2DF,On), (0x2E5,0x2ED,On), (0x2EF,0x2FF,On), (0x300,0x36F,Nsm), (0x374,0x375,On), (0x37E,0x37E,On),
    (0x384,0x385,On), (0x387,0x387,On), (0x3F6,0x3F6,On), (0x483,0x489,Nsm), (0x58A,0x58A,On), (0x58D,0x58E,On),
    (0x58F,0x58F,Et), (0x590,0x590,R), (0x591,0x5BD,Nsm), (0x5BE,0x5BE,R), (0x5BF,0x5BF,Nsm), (0x5C0,0x5C0,R),
    (0x5C1,0x5C2,Nsm), (0x5C3,0x5C3,R), (0x5C4,0x5C5,Nsm), (0x5C6,0x5C6,R), (0x5C7,0x5C7,Nsm), (0x5C8,0x5FF,R),
    (0x600,0x605,An), (0x606,0x607,On), (0x608,0x608,Al), (0x609,0x60A,Et), (0x60B,0x60B,Al), (0x60C,0x60C,Cs),
    (0x60D,0x60D,Al), (0x60E,0x60F,On), (0x610,0x61A,Nsm), (0x61B,0x64A,Al), (0x64B,0x65F,Nsm), (0x660,0x669,An),
    (0x66A,0x66A,Et), (0x66B,0x66C,An), (0x66D,0x66F,Al), (0x670,0x670,Nsm), (0x671,0x6D5,Al), (0x6D6,0x6DC,Nsm),
    (0x6DD,0x6DD,An), (0x6DE,0x6DE,On), (0x6DF,0x6E4,Nsm), (0x6E5,0x6E6,Al), (0x6E7,0x6E8,Nsm), (0x6E9,0x6E9,On),
    (0x6EA,0x6ED,Nsm), (0x6EE,0x6EF,Al), (0x6F0,0x6F9,En), (0x6FA,0x710,Al), (0x711,0x711,Nsm), (0x712,0x72F,Al),
    (0x730,0x74A,Nsm), (0x74B,0x7A5,Al), (0x7A6,0x7B0,Nsm), (0x7B1,0x7BF,Al), (0x7C0,0x7EA,R), (0x7EB,0x7F3,Nsm),
    (0x7F4,0x7F5,R), (0x7F6,0x7F9,On), (0x7FA,0x7FC,R), (0x7FD,0x7FD,Nsm), (0x7FE,0x815,R), (0x816,0x819,Nsm),
    (0x81A,0x81A,R), (0x81B,0x823,Nsm), (0x824,0x824,R), (0x825,0x827,Nsm), (0x828,0x828,R), (0x829,0x82D,Nsm),
    (0x82E,0x858,R), (0x859,0x85B,Nsm), (0x85C,0x85F,R), (0x860,0x88F,Al), (0x890,0x891,An), (0x892,0x896,Al),
    (0x897,0x89F,Nsm), (0x8A0,0x8C9,Al), (0x8CA,0x8E1,Nsm), (0x8E2,0x8E2,An), (0x8E3,0x902,Nsm), (0x93A,0x93A,Nsm),
    (0x93C,0x93C,Nsm), (0x941,0x948,Nsm), (0x94D,0x94D,Nsm), (0x951,0x957,Nsm), (0x962,0x963,Nsm), (0x981,0x981,Nsm),
    (0x9BC,0x9BC,Nsm), (0x9C1,0x9C4,Nsm), (0x9CD,0x9CD,Nsm), (0x9E2,0x9E3,Nsm), (0x9F2,0x9F3,Et), (0x9FB,0x9FB,Et),
    (0x9FE,0x9FE,Nsm), (0xA01,0xA02,Nsm), (0xA3C,0xA3C,Nsm), (0xA41,0xA42,Nsm), (0xA47,0xA48,Nsm), (0xA4B,0xA4D,Nsm),
    (0xA51,0xA51,Nsm), (0xA70,0xA71,Nsm), (0xA75,0xA75,Nsm), (0xA81,0xA82,Nsm), (0xABC,0xABC,Nsm), (0xAC1,0xAC5,Nsm),
    (0xAC7,0xAC8,Nsm), (0xACD,0xACD,Nsm), (0xAE2,0xAE3,Nsm), (0xAF1,0xAF1,Et), (0xAFA,0xAFF,Nsm), (0xB01,0xB01,Nsm),
    (0xB3C,0xB3C,Nsm), (0xB3F,0xB3F,Nsm), (0xB41,0xB44,Nsm), (0xB4D,0xB4D,Nsm), (0xB55,0xB56,Nsm), (0xB62,0xB63,Nsm),
    (0xB82,0xB82,Nsm), (0xBC0,0xBC0,Nsm), (0xBCD,0xBCD,Nsm), (0xBF3,0xBF8,On), (0xBF9,0xBF9,Et), (0xBFA,0xBFA,On),
    (0xC00,0xC00,Nsm), (0xC04,0xC04,Nsm), (0xC3C,0xC3C,Nsm), (0xC3E,0xC40,Nsm), (0xC46,0xC48,Nsm), (0xC4A,0xC4D,Nsm),
    (0xC55,0xC56,Nsm), (0xC62,0xC63,Nsm), (0xC78,0xC7E,On), (0xC81,0xC81,Nsm), (0xCBC,0xCBC,Nsm), (0xCCC,0xCCD,Nsm),
    (0xCE2,0xCE3,Nsm), (0xD00,0xD01,Nsm), (0xD3B,0xD3C,Nsm), (0xD41,0xD44,Nsm), (0xD4D,0xD4D,Nsm), (0xD62,0xD63,Nsm),
    (0xD81,0xD81,Nsm), (0xDCA,0xDCA,Nsm), (0xDD2,0xDD4,Nsm), (0xDD6,0xDD6,Nsm), (0xE31,0xE31,Nsm), (0xE34,0xE3A,Nsm),
    (0xE3F,0xE3F,Et), (0xE47,0xE4E,Nsm), (0xEB1,0xEB1,Nsm), (0xEB4,0xEBC,Nsm), (0xEC8,0xECE,Nsm), (0xF18,0xF19,Nsm),
    (0xF35,0xF35,Nsm), (0xF37,0xF37,Nsm), (0xF39,0xF39,Nsm), (0xF3A,0xF3D,On), (0xF71,0xF7E,Nsm), (0xF80,0xF84,Nsm),
    (0xF86,0xF87,Nsm), (0xF8D,0xF97,Nsm), (0xF99,0xFBC,Nsm), (0xFC6,0xFC6,Nsm), (0x102D,0x1030,Nsm), (0x1032,0x1037,Nsm),
    (0x1039,0x103A,Nsm), (0x103D,0x103E,Nsm), (0x1058,0x1059,Nsm), (0x105E,0x1060,Nsm), (0x1071,0x1074,Nsm), (0x1082,0x1082,Nsm),
    (0x1085,0x1086,Nsm), (0x108D,0x108D,Nsm), (0x109D,0x109D,Nsm), (0x135D,0x135F,Nsm), (0x1390,0x1399,On), (0x1400,0x1400,On),
    (0x1680,0x1680,Ws), (0x169B,0x169C,On), (0x1712,0x1714,Nsm), (0x1732,0x1733,Nsm), (0x1752,0x1753,Nsm), (0x1772,0x1773,Nsm),
    (0x17B4,0x17B5,Nsm), (0x17B7,0x17BD,Nsm), (0x17C6,0x17C6,Nsm), (0x17C9,0x17D3,Nsm), (0x17DB,0x17DB,Et), (0x17DD,0x17DD,Nsm),
    (0x17F0,0x17F9,On), (0x1800,0x180A,On), (0x180B,0x180D,Nsm), (0x180E,0x180E,Bn), (0x180F,0x180F,Nsm), (0x1885,0x1886,Nsm),
    (0x18A9,0x18A9,Nsm), (0x1920,0x1922,Nsm), (0x1927,0x1928,Nsm), (0x1932,0x1932,Nsm), (0x1939,0x193B,Nsm), (0x1940,0x1940,On),
    (0x1944,0x1945,On), (0x19DE,0x19FF,On), (0x1A17,0x1A18,Nsm), (0x1A1B,0x1A1B,Nsm), (0x1A56,0x1A56,Nsm), (0x1A58,0x1A5E,Nsm),
    (0x1A60,0x1A60,Nsm), (0x1A62,0x1A62,Nsm), (0x1A65,0x1A6C,Nsm), (0x1A73,0x1A7C,Nsm), (0x1A7F,0x1A7F,Nsm), (0x1AB0,0x1ACE,Nsm),
    (0x1B00,0x1B03,Nsm), (0x1B34,0x1B34,Nsm), (0x1B36,0x1B3A,Nsm), (0x1B3C,0x1B3C,Nsm), (0x1B42,0x1B42,Nsm), (0x1B6B,0x1B73,Nsm),
    (0x1B80,0x1B81,Nsm), (0x1BA2,0x1BA5,Nsm), (0x1BA8,0x1BA9,Nsm), (0x1BAB,0x1BAD,Nsm), (0x1BE6,0x1BE6,Nsm), (0x1BE8,0x1BE9,Nsm),
    (0x1BED,0x1BED,Nsm), (0x1BEF,0x1BF1,Nsm), (0x1C2C,0x1C33,Nsm), (0x1C36,0x1C37,Nsm), (0x1CD0,0x1CD2,Nsm), (0x1CD4,0x1CE0,Nsm),
    (0x1CE2,0x1CE8,Nsm), (0x1CED,0x1CED,Nsm), (0x1CF4,0x1CF4,Nsm), (0x1CF8,0x1CF9,Nsm), (0x1DC0,0x1DFF,Nsm), (0x1FBD,0x1FBD,On),
    (0x1FBF,0x1FC1,On), (0x1FCD,0x1FCF,On), (0x1FDD,0x1FDF,On), (0x1FED,0x1FEF,On), (0x1FFD,0x1FFE,On), (0x2000,0x200A,Ws),
    (0x200B,0x200D,Bn), (0x200F,0x200F,R), (0x2010,0x2027,On), (0x2028,0x2028,Ws), (0x2029,0x2029,B), (0x202A,0x202A,Lre),
    (0x202B,0x202B,Rle), (0x202C,0x202C,Pdf), (0x202D,0x202D,Lro), (0x202E,0x202E,Rlo), (0x202F,0x202F,Cs), (0x2030,0x2034,Et),
    (0x2035,0x2043,On), (0x2044,0x2044,Cs), (0x2045,0x205E,On), (0x205F,0x205F,Ws), (0x2060,0x2065,Bn), (0x2066,0x2066,Lri),
    (0x2067,0x2067,Rli), (0x2068,0x2068,Fsi), (0x2069,0x2069,Pdi), (0x206A,0x206F,Bn), (0x2070,0x2070,En), (0x2074,0x2079,En),
    (0x207A,0x207B,Es), (0x207C,0x207E,On), (0x2080,0x2089,En), (0x208A,0x208B,Es), (0x208C,0x208E,On), (0x20A0,0x20CF,Et),
    (0x20D0,0x20F0,Nsm), (0x2100,0x2101,On), (0x2103,0x2106,On), (0x2108,0x2109,On), (0x2114,0x2114,On), (0x2116,0x2118,On),
    (0x211E,0x2123,On), (0x2125,0x2125,On), (0x2127,0x2127,On), (0x2129,0x2129,On), (0x212E,0x212E,Et), (0x213A,0x213B,On),
    (0x2140,0x2144,On), (0x214A,0x214D,On), (0x2150,0x215F,On), (0x2189,0x218B,On), (0x2190,0x2211,On), (0x2212,0x2212,Es),
    (0x2213,0x2213,Et), (0x2214,0x2335,On), (0x237B,0x2394,On), (0x2396,0x2429,On), (0x2440,0x244A,On), (0x2460,0x2487,On),
    (0x2488,0x249B,En), (0x24EA,0x26AB,On), (0x26AD,0x27FF,On), (0x2900,0x2B73,On), (0x2B76,0x2B95,On), (0x2B97,0x2BFF,On),
    (0x2CE5,0x2CEA,On), (0x2CEF,0x2CF1,Nsm), (0x2CF9,0x2CFF,On), (0x2D7F,0x2D7F,Nsm), (0x2DE0,0x2DFF,Nsm), (0x2E00,0x2E5D,On),
    (0x2E80,0x2E99,On), (0x2E9B,0x2EF3,On), (0x2F00,0x2FD5,On), (0x2FF0,0x2FFF,On), (0x3000,0x3000,Ws), (0x3001,0x3004,On),
    (0x3008,0x3020,On), (0x302A,0x302D,Nsm), (0x3030,0x3030,On), (0x3036,0x3037,On), (0x303D,0x303F,On), (0x3099,0x309A,Nsm),
    (0x309B,0x309C,On), (0x30A0,0x30A0,On), (0x30FB,0x30FB,On), (0x31C0,0x31E5,On), (0x31EF,0x31EF,On), (0x321D,0x321E,On),
    (0x3250,0x325F,On), (0x327C,0x327E,On), (0x32B1,0x32BF,On), (0x32CC,0x32CF,On), (0x3377,0x337A,On), (0x33DE,0x33DF,On),
    (0x33FF,0x33FF,On), (0x4DC0,0x4DFF,On), (0xA490,0xA4C6,On), (0xA60D,0xA60F,On), (0xA66F,0xA672,Nsm), (0xA673,0xA673,On),
    (0xA674,0xA67D,Nsm), (0xA67E,0xA67F,On), (0xA69E,0xA69F,Nsm), (0xA6F0,0xA6F1,Nsm), (0xA700,0xA721,On), (0xA788,0xA788,On),
    (0xA802,0xA802,Nsm), (0xA806,0xA806,Nsm), (0xA80B,0xA80B,Nsm), (0xA825,0xA826,Nsm), (0xA828,0xA82B,On), (0xA82C,0xA82C,Nsm),
    (0xA838,0xA839,Et), (0xA874,0xA877,On), (0xA8C4,0xA8C5,Nsm), (0xA8E0,0xA8F1,Nsm), (0xA8FF,0xA8FF,Nsm), (0xA926,0xA92D,Nsm),
    (0xA947,0xA951,Nsm), (0xA980,0xA982,Nsm), (0xA9B3,0xA9B3,Nsm), (0xA9B6,0xA9B9,Nsm), (0xA9BC,0xA9BD,Nsm), (0xA9E5,0xA9E5,Nsm),
    (0xAA29,0xAA2E,Nsm), (0xAA31,0xAA32,Nsm), (0xAA35,0xAA36,Nsm), (0xAA43,0xAA43,Nsm), (0xAA4C,0xAA4C,Nsm), (0xAA7C,0xAA7C,Nsm),
    (0xAAB0,0xAAB0,Nsm), (0xAAB2,0xAAB4,Nsm), (0xAAB7,0xAAB8,Nsm), (0xAABE,0xAABF,Nsm), (0xAAC1,0xAAC1,Nsm), (0xAAEC,0xAAED,Nsm),
    (0xAAF6,0xAAF6,Nsm), (0xAB6A,0xAB6B,On), (0xABE5,0xABE5,Nsm), (0xABE8,0xABE8,Nsm), (0xABED,0xABED,Nsm), (0xFB1D,0xFB1D,R),
    (0xFB1E,0xFB1E,Nsm), (0xFB1F,0xFB28,R), (0xFB29,0xFB29,Es), (0xFB2A,0xFB4F,R), (0xFB50,0xFD3D,Al), (0xFD3E,0xFD4F,On),
    (0xFD50,0xFDCE,Al), (0xFDCF,0xFDCF,On), (0xFDD0,0xFDEF,Bn), (0xFDF0,0xFDFC,Al), (0xFDFD,0xFDFF,On), (0xFE00,0xFE0F,Nsm),
    (0xFE10,0xFE19,On), (0xFE20,0xFE2F,Nsm), (0xFE30,0xFE4F,On), (0xFE50,0xFE50,Cs), (0xFE51,0xFE51,On), (0xFE52,0xFE52,Cs),
    (0xFE54,0xFE54,On), (0xFE55,0xFE55,Cs), (0xFE56,0xFE5E,On), (0xFE5F,0xFE5F,Et), (0xFE60,0xFE61,On), (0xFE62,0xFE63,Es),
    (0xFE64,0xFE66,On), (0xFE68,0xFE68,On), (0xFE69,0xFE6A,Et), (0xFE6B,0xFE6B,On), (0xFE70,0xFEFE,Al), (0xFEFF,0xFEFF,Bn),
    (0xFF01,0xFF02,On), (0xFF03,0xFF05,Et), (0xFF06,0xFF0A,On), (0xFF0B,0xFF0B,Es), (0xFF0C,0xFF0C,Cs), (0xFF0D,0xFF0D,Es),
    (0xFF0E,0xFF0F,Cs), (0xFF10,0xFF19,En), (0xFF1A,0xFF1A,Cs), (0xFF1B,0xFF20,On), (0xFF3B,0xFF40,On), (0xFF5B,0xFF65,On),
    (0xFFE0,0xFFE1,Et), (0xFFE2,0xFFE4,On), (0xFFE5,0xFFE6,Et), (0xFFE8,0xFFEE,On), (0xFFF0,0xFFF8,Bn), (0xFFF9,0xFFFD,On),
    (0xFFFE,0xFFFF,Bn), (0x10101,0x10101,On), (0x10140,0x1018C,On), (0x10190,0x1019C,On), (0x101A0,0x101A0,On), (0x101FD,0x101FD,Nsm),
    (0x102E0,0x102E0,Nsm), (0x102E1,0x102FB,En), (0x10376,0x1037A,Nsm), (0x10800,0x1091E,R), (0x1091F,0x1091F,On), (0x10920,0x10A00,R),
    (0x10A01,0x10A03,Nsm), (0x10A04,0x10A04,R), (0x10A05,0x10A06,Nsm), (0x10A07,0x10A0B,R), (0x10A0C,0x10A0F,Nsm), (0x10A10,0x10A37,R),
    (0x10A38,0x10A3A,Nsm), (0x10A3B,0x10A3E,R), (0x10A3F,0x10A3F,Nsm), (0x10A40,0x10AE4,R), (0x10AE5,0x10AE6,Nsm), (0x10AE7,0x10B38,R),
    (0x10B39,0x10B3F,On), (0x10B40,0x10CFF,R), (0x10D00,0x10D23,Al), (0x10D24,0x10D27,Nsm), (0x10D28,0x10D2F,Al), (0x10D30,0x10D39,An),
    (0x10D3A,0x10D3F,Al), (0x10D40,0x10D49,An), (0x10D4A,0x10D68,R), (0x10D69,0x10D6D,Nsm), (0x10D6E,0x10D6E,On), (0x10D6F,0x10E5F,R),
    (0x10E60,0x10E7E,An), (0x10E7F,0x10EAA,R), (0x10EAB,0x10EAC,Nsm), (0x10EAD,0x10EBF,R), (0x10EC0,0x10EFB,Al), (0x10EFC,0x10EFF,Nsm),
    (0x10F00,0x10F2F,R), (0x10F30,0x10F45,Al), (0x10F46,0x10F50,Nsm), (0x10F51,0x10F6F,Al), (0x10F70,0x10F81,R), (0x10F82,0x10F85,Nsm),
    (0x10F86,0x10FFF,R), (0x11001,0x11001,Nsm), (0x11038,0x11046,Nsm), (0x11052,0x11065,On), (0x11070,0x11070,Nsm), (0x11073,0x11074,Nsm),
    (0x1107F,0x11081,Nsm), (0x110B3,0x110B6,Nsm), (0x110B9,0x110BA,Nsm), (0x110C2,0x110C2,Nsm), (0x11100,0x11102,Nsm), (0x11127,0x1112B,Nsm),
    (0x1112D,0x11134,Nsm), (0x11173,0x11173,Nsm), (0x11180,0x11181,Nsm), (0x111B6,0x111BE,Nsm), (0x111C9,0x111CC,Nsm), (0x111CF,0x111CF,Nsm),
    (0x1122F,0x11231,Nsm), (0x11234,0x11234,Nsm), (0x11236,0x11237,Nsm), (0x1123E,0x1123E,Nsm), (0x11241,0x11241,Nsm), (0x112DF,0x112DF,Nsm),
    (0x112E3,0x112EA,Nsm), (0x11300,0x11301,Nsm), (0x1133B,0x1133C,Nsm), (0x11340,0x11340,Nsm), (0x11366,0x1136C,Nsm), (0x11370,0x11374,Nsm),
    (0x113BB,0x113C0,Nsm), (0x113CE,0x113CE,Nsm), (0x113D0,0x113D0,Nsm), (0x113D2,0x113D2,Nsm), (0x113E1,0x113E2,Nsm), (0x11438,0x1143F,Nsm),
    (0x11442,0x11444,Nsm), (0x11446,0x11446,Nsm), (0x1145E,0x1145E,Nsm), (0x114B3,0x114B8,Nsm), (0x114BA,0x114BA,Nsm), (0x114BF,0x114C0,Nsm),
    (0x114C2,0x114C3,Nsm), (0x115B2,0x115B5,Nsm), (0x115BC,0x115BD,Nsm), (0x115BF,0x115C0,Nsm), (0x115DC,0x115DD,Nsm), (0x11633,0x1163A,Nsm),
    (0x1163D,0x1163D,Nsm), (0x1163F,0x11640,Nsm), (0x11660,0x1166C,On), (0x116AB,0x116AB,Nsm), (0x116AD,0x116AD,Nsm), (0x116B0,0x116B5,Nsm),
    (0x116B7,0x116B7,Nsm), (0x1171D,0x1171D,Nsm), (0x1171F,0x1171F,Nsm), (0x11722,0x11725,Nsm), (0x11727,0x1172B,Nsm), (0x1182F,0x11837,Nsm),
    (0x11839,0x1183A,Nsm), (0x1193B,0x1193C,Nsm), (0x1193E,0x1193E,Nsm), (0x11943,0x11943,Nsm), (0x119D4,0x119D7,Nsm), (0x119DA,0x119DB,Nsm),
    (0x119E0,0x119E0,Nsm), (0x11A01,0x11A06,Nsm), (0x11A09,0x11A0A,Nsm), (0x11A33,0x11A38,Nsm), (0x11A3B,0x11A3E,Nsm), (0x11A47,0x11A47,Nsm),
    (0x11A51,0x11A56,Nsm), (0x11A59,0x11A5B,Nsm), (0x11A8A,0x11A96,Nsm), (0x11A98,0x11A99,Nsm), (0x11C30,0x11C36,Nsm), (0x11C38,0x11C3D,Nsm),
    (0x11C92,0x11CA7,Nsm), (0x11CAA,0x11CB0,Nsm), (0x11CB2,0x11CB3,Nsm), (0x11CB5,0x11CB6,Nsm), (0x11D31,0x11D36,Nsm), (0x11D3A,0x11D3A,Nsm),
    (0x11D3C,0x11D3D,Nsm), (0x11D3F,0x11D45,Nsm), (0x11D47,0x11D47,Nsm), (0x11D90,0x11D91,Nsm), (0x11D95,0x11D95,Nsm), (0x11D97,0x11D97,Nsm),
    (0x11EF3,0x11EF4,Nsm), (0x11F00,0x11F01,Nsm), (0x11F36,0x11F3A,Nsm), (0x11F40,0x11F40,Nsm), (0x11F42,0x11F42,Nsm), (0x11F5A,0x11F5A,Nsm),
    (0x11FD5,0x11FDC,On), (0x11FDD,0x11FE0,Et), (0x11FE1,0x11FF1,On), (0x13440,0x13440,Nsm), (0x13447,0x13455,Nsm), (0x1611E,0x16129,Nsm),
    (0x1612D,0x1612F,Nsm), (0x16AF0,0x16AF4,Nsm), (0x16B30,0x16B36,Nsm), (0x16F4F,0x16F4F,Nsm), (0x16F8F,0x16F92,Nsm), (0x16FE2,0x16FE2,On),
    (0x16FE4,0x16FE4,Nsm), (0x1BC9D,0x1BC9E,Nsm), (0x1BCA0,0x1BCA3,Bn), (0x1CC00,0x1CCD5,On), (0x1CCF0,0x1CCF9,En), (0x1CD00,0x1CEB3,On),
    (0x1CF00,0x1CF2D,Nsm), (0x1CF30,0x1CF46,Nsm), (0x1D167,0x1D169,Nsm), (0x1D173,0x1D17A,Bn), (0x1D17B,0x1D182,Nsm), (0x1D185,0x1D18B,Nsm),
    (0x1D1AA,0x1D1AD,Nsm), (0x1D1E9,0x1D1EA,On), (0x1D200,0x1D241,On), (0x1D242,0x1D244,Nsm), (0x1D245,0x1D245,On), (0x1D300,0x1D356,On),
    (0x1D6C1,0x1D6C1,On), (0x1D6DB,0x1D6DB,On), (0x1D6FB,0x1D6FB,On), (0x1D715,0x1D715,On), (0x1D735,0x1D735,On), (0x1D74F,0x1D74F,On),
    (0x1D76F,0x1D76F,On), (0x1D789,0x1D789,On), (0x1D7A9,0x1D7A9,On), (0x1D7C3,0x1D7C3,On), (0x1D7CE,0x1D7FF,En), (0x1DA00,0x1DA36,Nsm),
    (0x1DA3B,0x1DA6C,Nsm), (0x1DA75,0x1DA75,Nsm), (0x1DA84,0x1DA84,Nsm), (0x1DA9B,0x1DA9F,Nsm), (0x1DAA1,0x1DAAF,Nsm), (0x1E000,0x1E006,Nsm),
    (0x1E008,0x1E018,Nsm), (0x1E01B,0x1E021,Nsm), (0x1E023,0x1E024,Nsm), (0x1E026,0x1E02A,Nsm), (0x1E08F,0x1E08F,Nsm), (0x1E130,0x1E136,Nsm),
    (0x1E2AE,0x1E2AE,Nsm), (0x1E2EC,0x1E2EF,Nsm), (0x1E2FF,0x1E2FF,Et), (0x1E4EC,0x1E4EF,Nsm), (0x1E5EE,0x1E5EF,Nsm), (0x1E800,0x1E8CF,R),
    (0x1E8D0,0x1E8D6,Nsm), (0x1E8D7,0x1E943,R), (0x1E944,0x1E94A,Nsm), (0x1E94B,0x1EC6F,R), (0x1EC70,0x1ECBF,Al), (0x1ECC0,0x1ECFF,R),
    (0x1ED00,0x1ED4F,Al), (0x1ED50,0x1EDFF,R), (0x1EE00,0x1EEEF,Al), (0x1EEF0,0x1EEF1,On), (0x1EEF2,0x1EEFF,Al), (0x1EF00,0x1EFFF,R),
    (0x1F000,0x1F02B,On), (0x1F030,0x1F093,On), (0x1F0A0,0x1F0AE,On), (0x1F0B1,0x1F0BF,On), (0x1F0C1,0x1F0CF,On), (0x1F0D1,0x1F0F5,On),
    (0x1F100,0x1F10A,En), (0x1F10B,0x1F10F,On), (0x1F12F,0x1F12F,On), (0x1F16A,0x1F16F,On), (0x1F1AD,0x1F1AD,On), (0x1F260,0x1F265,On),
    (0x1F300,0x1F6D7,On), (0x1F6DC,0x1F6EC,On), (0x1F6F0,0x1F6FC,On), (0x1F700,0x1F776,On), (0x1F77B,0x1F7D9,On), (0x1F7E0,0x1F7EB,On),
    (0x1F7F0,0x1F7F0,On), (0x1F800,0x1F80B,On), (0x1F810,0x1F847,On), (0x1F850,0x1F859,On), (0x1F860,0x1F887,On), (0x1F890,0x1F8AD,On),
    (0x1F8B0,0x1F8BB,On), (0x1F8C0,0x1F8C1,On), (0x1F900,0x1FA53,On), (0x1FA60,0x1FA6D,On), (0x1FA70,0x1FA7C,On), (0x1FA80,0x1FA89,On),
    (0x1FA8F,0x1FAC6,On), (0x1FACE,0x1FADC,On), (0x1FADF,0x1FAE9,On), (0x1FAF0,0x1FAF8,On), (0x1FB00,0x1FB92,On), (0x1FB94,0x1FBEF,On),
    (0x1FBF0,0x1FBF9,En), (0x1FFFE,0x1FFFF,Bn), (0x2FFFE,0x2FFFF,Bn), (0x3FFFE,0x3FFFF,Bn), (0x4FFFE,0x4FFFF,Bn), (0x5FFFE,0x5FFFF,Bn),
    (0x6FFFE,0x6FFFF,Bn), (0x7FFFE,0x7FFFF,Bn), (0x8FFFE,0x8FFFF,Bn), (0x9FFFE,0x9FFFF,Bn), (0xAFFFE,0xAFFFF,Bn), (0xBFFFE,0xBFFFF,Bn),
    (0xCFFFE,0xCFFFF,Bn), (0xDFFFE,0xE00FF,Bn), (0xE0100,0xE01EF,Nsm), (0xE01F0,0xE0FFF,Bn), (0xEFFFE,0xEFFFF,Bn), (0xFFFFE,0xFFFFF,Bn),
    (0x10FFFE,0x10FFFF,Bn),
    ]
};

#[rustfmt::skip]
const BIDI_BRACKETS: &[(u32, u32, bool)] = {
    const T: bool = true;
    const F: bool = false;
    &[
    (0x28,0x29,T), (0x29,0x28,F), (0x5B,0x5D,T), (0x5D,0x5B,F), (0x7B,0x7D,T), (0x7D,0x7B,F), (0xF3A,0xF3B,T),
    (0xF3B,0xF3A,F), (0xF3C,0xF3D,T), (0xF3D,0xF3C,F), (0x169B,0x169C,T), (0x169C,0x169B,F), (0x2045,0x2046,T), (0x2046,0x2045,F),
    (0x207D,0x207E,T), (0x207E,0x207D,F), (0x208D,0x208E,T), (0x208E,0x208D,F), (0x2308,0x2309,T), (0x2309,0x2308,F), (0x230A,0x230B,T),
    (0x230B,0x230A,F), (0x2329,0x232A,T), (0x232A,0x2329,F), (0x2768,0x2769,T), (0x2769,0x2768,F), (0x276A,0x276B,T), (0x276B,0x276A,F),
    (0x276C,0x276D,T), (0x276D,0x276C,F), (0x276E,0x276F,T), (0x276F,0x276E,F), (0x2770,0x2771,T), (0x2771,0x2770,F), (0x2772,0x2773,T),
    (0x2773,0x2772,F), (0x2774,0x2775,T), (0x2775,0x2774,F), (0x27C5,0x27C6,T), (0x27C6,0x27C5,F), (0x27E6,0x27E7,T), (0x27E7,0x27E6,F),
    (0x27E8,0x27E9,T), (0x27E9,0x27E8,F), (0x27EA,0x27EB,T), (0x27EB,0x27EA,F), (0x27EC,0x27ED,T), (0x27ED,0x27EC,F), (0x27EE,0x27EF,T),
    (0x27EF,0x27EE,F), (0x2983,0x2984,T), (0x2984,0x2983,F), (0x2985,0x2986,T), (0x2986,0x2985,F), (0x2987,0x2988,T), (0x2988,0x2987,F),
    (0x2989,0x298A,T), (0x298A,0x2989,F), (0x298B,0x298C,T), (0x298C,0x298B,F), (0x298D,0x2990,T), (0x298E,0x298F,F), (0x298F,0x298E,T),
    (0x2990,0x298D,F), (0x2991,0x2992,T), (0x2992,0x2991,F), (0x2993,0x2994,T), (0x2994,0x2993,F), (0x2995,0x2996,T), (0x2996,0x2995,F),
    (0x2997,0x2998,T), (0x2998,0x2997,F), (0x29D8,0x29D9,T), (0x29D9,0x29D8,F), (0x29DA,0x29DB,T), (0x29DB,0x29DA,F), (0x29FC,0x29FD,T),
    (0x29FD,0x29FC,F), (0x2E22,0x2E23,T), (0x2E23,0x2E22,F), (0x2E24,0x2E25,T), (0x2E25,0x2E24,F), (0x2E26,0x2E27,T), (0x2E27,0x2E26,F),
    (0x2E28,0x2E29,T), (0x2E29,0x2E28,F), (0x2E55,0x2E56,T), (0x2E56,0x2E55,F), (0x2E57,0x2E58,T), (0x2E58,0x2E57,F), (0x2E59,0x2E5A,T),
    (0x2E5A,0x2E59,F), (0x2E5B,0x2E5C,T), (0x2E5C,0x2E5B,F), (0x3008,0x3009,T), (0x3009,0x3008,F), (0x300A,0x300B,T), (0x300B,0x300A,F),
    (0x300C,0x300D,T), (0x300D,0x300C,F), (0x300E,0x300F,T), (0x300F,0x300E,F), (0x3010,0x3011,T), (0x3011,0x3010,F), (0x3014,0x3015,T),
    (0x3015,0x3014,F), (0x3016,0x3017,T), (0x3017,0x3016,F), (0x3018,0x3019,T), (0x3019,0x3018,F), (0x301A,0x301B,T), (0x301B,0x301A,F),
    (0xFE59,0xFE5A,T), (0xFE5A,0xFE59,F), (0xFE5B,0xFE5C,T), (0xFE5C,0xFE5B,F), (0xFE5D,0xFE5E,T), (0xFE5E,0xFE5D,F), (0xFF08,0xFF09,T),
    (0xFF09,0xFF08,F), (0xFF3B,0xFF3D,T), (0xFF3D,0xFF3B,F), (0xFF5B,0xFF5D,T), (0xFF5D,0xFF5B,F), (0xFF5F,0xFF60,T), (0xFF60,0xFF5F,F),
    (0xFF62,0xFF63,T), (0xFF63,0xFF62,F),
    ]
};
