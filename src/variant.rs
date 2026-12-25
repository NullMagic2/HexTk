//! Typed action values and GVariant text format parsing/formatting.

use std::fmt;

pub(crate) const MAX_VARIANT_DEPTH: usize = 64;
pub(crate) const MAX_VARIANT_TYPE_BYTES: usize = 255;

const DOUBLE_FRAC_BITS: u32 = 52;
const DOUBLE_FRAC_MASK: u64 = (1_u64 << 52) - 1;
const DOUBLE_SIGN_MASK: u64 = 1_u64 << 63;
const DOUBLE_MAX_EXP: i32 = 1023;
const DOUBLE_MIN_NORMAL: i32 = -1022;
const DOUBLE_MIN_SUBNORMAL: i32 = -1074;
const EXP_CLAMP: i64 = 1 << 60;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VariantBasicType {
    Boolean, Byte, Int16, Uint16, Int32, Uint32, Int64, Uint64, Handle, Double, String, ObjectPath, Signature,
}

const BASIC_META: [(VariantBasicType, u8, &str); 13] = [
    (VariantBasicType::Boolean, b'b', "boolean"),
    (VariantBasicType::Byte, b'y', "byte"),
    (VariantBasicType::Int16, b'n', "int16"),
    (VariantBasicType::Uint16, b'q', "uint16"),
    (VariantBasicType::Int32, b'i', "int32"),
    (VariantBasicType::Uint32, b'u', "uint32"),
    (VariantBasicType::Int64, b'x', "int64"),
    (VariantBasicType::Uint64, b't', "uint64"),
    (VariantBasicType::Handle, b'h', "handle"),
    (VariantBasicType::Double, b'd', "double"),
    (VariantBasicType::String, b's', "string"),
    (VariantBasicType::ObjectPath, b'o', "objectpath"),
    (VariantBasicType::Signature, b'g', "signature"),
];

impl VariantBasicType {
    pub const fn code(self) -> char {
        let mut i = 0;
        while i < BASIC_META.len() {
            if BASIC_META[i].0 as u8 == self as u8 { return BASIC_META[i].1 as char; }
            i += 1;
        }
        'b'
    }
    fn from_code(c: u8) -> Option<Self> { BASIC_META.iter().find(|m| m.1 == c).map(|m| m.0) }
    fn keyword(w: &str) -> Option<Self> { BASIC_META.iter().find(|m| m.2 == w).map(|m| m.0) }
    fn numeric(self) -> bool {
        !matches!(self, Self::Boolean | Self::String | Self::ObjectPath | Self::Signature)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VariantType {
    Basic(VariantBasicType),
    Array(Box<VariantType>),
    Tuple(Vec<VariantType>),
    DictEntry(Box<VariantType>, Box<VariantType>),
    Maybe(Box<VariantType>),
    Variant,
}

impl VariantType {
    fn validate(&self, depth: usize) -> Result<(), VariantTextError> {
        if depth >= MAX_VARIANT_DEPTH { return Err(err(0, VariantTextErrorKind::Depth)); }
        match self {
            Self::Array(c) | Self::Maybe(c) => c.validate(depth + 1),
            Self::Tuple(cs) => cs.iter().try_for_each(|c| c.validate(depth + 1)),
            Self::DictEntry(k, v) => {
                if !matches!(k.as_ref(), Self::Basic(_)) { return Err(err(0, VariantTextErrorKind::InvalidType)); }
                v.validate(depth + 1)
            }
            _ => Ok(()),
        }
    }

    pub fn parse(text: &str) -> Result<Self, VariantTextError> {
        if text.len() > MAX_VARIANT_TYPE_BYTES { return Err(err(MAX_VARIANT_TYPE_BYTES, VariantTextErrorKind::InvalidType)); }
        let mut off = 0;
        let res = parse_type(text.as_bytes(), &mut off, 0)?;
        if off != text.len() { return Err(err(off, VariantTextErrorKind::InvalidType)); }
        Ok(res)
    }

    pub fn signature(&self) -> String {
        let mut s = String::new();
        self.write_sig(&mut s);
        s
    }

    fn write_sig(&self, s: &mut String) {
        match self {
            Self::Basic(k) => s.push(k.code()),
            Self::Variant => s.push('v'),
            Self::Array(c) => { s.push('a'); c.write_sig(s); }
            Self::Maybe(c) => { s.push('m'); c.write_sig(s); }
            Self::Tuple(cs) => { s.push('('); for c in cs { c.write_sig(s); } s.push(')'); }
            Self::DictEntry(k, v) => { s.push('{'); k.write_sig(s); v.write_sig(s); s.push('}'); }
        }
    }
}

fn parse_type(b: &[u8], off: &mut usize, depth: usize) -> Result<VariantType, VariantTextError> {
    if depth >= MAX_VARIANT_DEPTH { return Err(err(*off, VariantTextErrorKind::Depth)); }
    let code = *b.get(*off).ok_or_else(|| err(*off, VariantTextErrorKind::InvalidType))?;
    *off += 1;
    if let Some(basic) = VariantBasicType::from_code(code) { return Ok(VariantType::Basic(basic)); }
    Ok(match code {
        b'v' => VariantType::Variant,
        b'a' => VariantType::Array(Box::new(parse_type(b, off, depth + 1)?)),
        b'm' => VariantType::Maybe(Box::new(parse_type(b, off, depth + 1)?)),
        b'(' => {
            let mut cs = Vec::new();
            while b.get(*off) != Some(&b')') { cs.push(parse_type(b, off, depth + 1)?); }
            *off += 1;
            VariantType::Tuple(cs)
        }
        b'{' => {
            let k = parse_type(b, off, depth + 1)?;
            if !matches!(k, VariantType::Basic(_)) { return Err(err(*off, VariantTextErrorKind::InvalidType)); }
            let v = parse_type(b, off, depth + 1)?;
            if b.get(*off) != Some(&b'}') { return Err(err(*off, VariantTextErrorKind::InvalidType)); }
            *off += 1;
            VariantType::DictEntry(Box::new(k), Box::new(v))
        }
        _ => return Err(err(*off - 1, VariantTextErrorKind::InvalidType)),
    })
}

#[derive(Clone, Debug, PartialEq)]
pub enum VariantValue {
    Boolean(bool), Byte(u8), Int16(i16), Uint16(u16), Int32(i32), Uint32(u32), Int64(i64), Uint64(u64),
    Handle(i32), Double(f64), String(String), ObjectPath(String), Signature(String),
    Array { element_type: VariantType, values: Vec<VariantValue> },
    Tuple(Vec<VariantValue>),
    DictEntry(Box<VariantValue>, Box<VariantValue>),
    Maybe { element_type: VariantType, value: Option<Box<VariantValue>> },
    Variant(Box<VariantValue>),
}

impl VariantValue {
    pub(crate) fn equivalent(&self, other: &Self) -> bool { self.eq_inner(other, false) }
    pub(crate) fn text_equivalent(&self, other: &Self) -> bool { self.eq_inner(other, true) }

    fn eq_inner(&self, other: &Self, text_id: bool) -> bool {
        use VariantValue as V;
        let all = |l: &[V], r: &[V]| l.len() == r.len() && l.iter().zip(r).all(|(a, b)| a.eq_inner(b, text_id));
        match (self, other) {
            (V::Double(a), V::Double(b)) => a.to_bits() == b.to_bits() || (text_id && a.is_nan() && b.is_nan() && a.is_sign_negative() == b.is_sign_negative()),
            (V::Array { element_type: a, values: l }, V::Array { element_type: b, values: r }) => a == b && all(l, r),
            (V::Tuple(l), V::Tuple(r)) => all(l, r),
            (V::DictEntry(ak, av), V::DictEntry(bk, bv)) => ak.eq_inner(bk, text_id) && av.eq_inner(bv, text_id),
            (V::Maybe { element_type: a, value: l }, V::Maybe { element_type: b, value: r }) => a == b && match (l, r) {
                (None, None) => true, (Some(a), Some(b)) => a.eq_inner(b, text_id), _ => false,
            },
            (V::Variant(a), V::Variant(b)) => a.eq_inner(b, text_id),
            (a, b) => a == b,
        }
    }

    pub fn value_type(&self) -> VariantType {
        use VariantBasicType as B;
        match self {
            Self::Boolean(_) => VariantType::Basic(B::Boolean), Self::Byte(_) => VariantType::Basic(B::Byte),
            Self::Int16(_) => VariantType::Basic(B::Int16), Self::Uint16(_) => VariantType::Basic(B::Uint16),
            Self::Int32(_) => VariantType::Basic(B::Int32), Self::Uint32(_) => VariantType::Basic(B::Uint32),
            Self::Int64(_) => VariantType::Basic(B::Int64), Self::Uint64(_) => VariantType::Basic(B::Uint64),
            Self::Handle(_) => VariantType::Basic(B::Handle), Self::Double(_) => VariantType::Basic(B::Double),
            Self::String(_) => VariantType::Basic(B::String), Self::ObjectPath(_) => VariantType::Basic(B::ObjectPath),
            Self::Signature(_) => VariantType::Basic(B::Signature),
            Self::Array { element_type, .. } => VariantType::Array(Box::new(element_type.clone())),
            Self::Maybe { element_type, .. } => VariantType::Maybe(Box::new(element_type.clone())),
            Self::Tuple(vs) => VariantType::Tuple(vs.iter().map(Self::value_type).collect()),
            Self::DictEntry(k, v) => VariantType::DictEntry(Box::new(k.value_type()), Box::new(v.value_type())),
            Self::Variant(_) => VariantType::Variant,
        }
    }

    pub(crate) fn checked_type(&self) -> Result<VariantType, VariantTextError> { self.checked_at(0) }

    fn checked_at(&self, depth: usize) -> Result<VariantType, VariantTextError> {
        if depth >= MAX_VARIANT_DEPTH { return Err(err(0, VariantTextErrorKind::Depth)); }
        let ch = |v: &Self| v.checked_at(depth + 1);
        let kind = match self {
            Self::String(t) | Self::ObjectPath(t) | Self::Signature(t) => {
                if t.contains('\0') { return Err(err(0, VariantTextErrorKind::EmbeddedNul)); }
                if matches!(self, Self::ObjectPath(_)) && !valid_object_path(t) { return Err(err(0, VariantTextErrorKind::InvalidObjectPath)); }
                if matches!(self, Self::Signature(_)) && !valid_bus_signature(t) { return Err(err(0, VariantTextErrorKind::InvalidSignature)); }
                self.value_type()
            }
            Self::Array { element_type, values } => {
                for v in values { if ch(v)? != *element_type { return Err(err(0, VariantTextErrorKind::TypeConflict)); } }
                VariantType::Array(Box::new(element_type.clone()))
            }
            Self::Maybe { element_type, value } => {
                if let Some(v) = value && ch(v)? != *element_type { return Err(err(0, VariantTextErrorKind::TypeConflict)); }
                VariantType::Maybe(Box::new(element_type.clone()))
            }
            Self::Tuple(vs) => VariantType::Tuple(vs.iter().map(ch).collect::<Result<_, _>>()?),
            Self::DictEntry(k, v) => VariantType::DictEntry(Box::new(ch(k)?), Box::new(ch(v)?)),
            Self::Variant(v) => { ch(v)?; VariantType::Variant }
            _ => self.value_type(),
        };
        kind.validate(depth)?;
        Ok(kind)
    }

    pub fn to_text(&self) -> Result<String, VariantTextError> {
        self.checked_type()?;
        let mut w = Writer { out: String::new(), pretty: false };
        w.write(self, true);
        Ok(w.out)
    }

    pub(crate) fn to_canonical_text(&self) -> Result<String, VariantTextError> {
        self.checked_type()?;
        let mut w = Writer { out: String::new(), pretty: true };
        w.write(self, true);
        Ok(w.out)
    }

    pub fn parse(text: &str) -> Result<Self, VariantTextError> {
        if let Some(off) = text.bytes().position(|b| b == 0) { return Err(err(off, VariantTextErrorKind::EmbeddedNul)); }
        let mut p = Parser { text, offset: 0 };
        let syn = p.value(0)?;
        p.space();
        if p.offset != text.len() { return Err(err(p.offset, VariantTextErrorKind::TrailingInput)); }
        let kind = syn.pattern()?.resolve(syn.offset)?;
        syn.convert(&kind, 0)
    }
}

struct Writer { out: String, pretty: bool }

impl Writer {
    fn push(&mut self, s: &str) { self.out.push_str(s); }
    fn annotation(&mut self, v: &VariantValue) { self.push("@"); self.push(&v.value_type().signature()); self.push(" "); }

    fn quoted(&mut self, text: &str) {
        let q = if self.pretty && text.contains('\'') { '"' } else { '\'' };
        self.out.push(q);
        for ch in text.chars() {
            if self.pretty {
                if crate::keysym::unicode_is_printable(ch) {
                    if ch == '\\' || ch == q { self.out.push('\\'); }
                    self.out.push(ch);
                } else {
                    match ch {
                        '\u{7}' => self.push("\\a"), '\u{8}' => self.push("\\b"), '\u{c}' => self.push("\\f"),
                        '\n' => self.push("\\n"), '\r' => self.push("\\r"), '\t' => self.push("\\t"), '\u{b}' => self.push("\\v"),
                        c if u32::from(c) <= 0xffff => self.push(&format!("\\u{:04x}", u32::from(c))),
                        c => self.push(&format!("\\U{:08x}", u32::from(c))),
                    }
                }
            } else {
                match ch {
                    '\'' => self.push("\\'"), '\\' => self.push("\\\\"), '\n' => self.push("\\n"),
                    '\r' => self.push("\\r"), '\t' => self.push("\\t"),
                    c if c.is_control() => self.push(&format!("\\u{:04x}", u32::from(c))),
                    c => self.out.push(c),
                }
            }
        }
        self.out.push(q);
    }

    fn pretty_bytes(&mut self, values: &[VariantValue]) -> bool {
        let bytes: Vec<u8> = values.iter().filter_map(|v| match v { VariantValue::Byte(b) => Some(*b), _ => None }).collect();
        let Some((0, body)) = bytes.split_last() else { return false; };
        if body.contains(&0) { return false; }
        let q = if body.contains(&b'\'') { "\"" } else { "'" };
        self.push("b"); self.push(q);
        for &b in body {
            match b {
                b'\x08' => self.push("\\b"), b'\x0c' => self.push("\\f"), b'\n' => self.push("\\n"),
                b'\r' => self.push("\\r"), b'\t' => self.push("\\t"), b'\x0b' => self.push("\\v"),
                b'\\' => self.push("\\\\"), b'"' => self.push("\\\""),
                b if b.is_ascii_graphic() || b == b' ' => self.out.push(char::from(b)),
                b => self.push(&format!("\\{b:03o}")),
            }
        }
        self.push(q);
        true
    }

    fn write(&mut self, value: &VariantValue, annotate: bool) {
        use VariantValue as V;
        if annotate {
            if self.pretty {
                let kw = match value {
                    V::ObjectPath(_) => "objectpath ", V::Signature(_) => "signature ", V::Byte(_) => "byte ",
                    V::Int16(_) => "int16 ", V::Uint16(_) => "uint16 ", V::Uint32(_) => "uint32 ",
                    V::Int64(_) => "int64 ", V::Uint64(_) => "uint64 ", V::Handle(_) => "handle ", _ => "",
                };
                self.push(kw);
            } else {
                self.annotation(value);
            }
        }
        match value {
            V::Boolean(b) => self.push(if *b { "true" } else { "false" }),
            V::Byte(b) => self.push(&format!("0x{b:02x}")),
            V::Int16(v) => self.push(&v.to_string()), V::Uint16(v) => self.push(&v.to_string()),
            V::Int32(v) | V::Handle(v) => self.push(&v.to_string()), V::Uint32(v) => self.push(&v.to_string()),
            V::Int64(v) => self.push(&v.to_string()), V::Uint64(v) => self.push(&v.to_string()),
            V::Double(v) if self.pretty => self.push(&pretty_double(*v)),
            V::Double(v) if v.is_nan() => self.push(if v.is_sign_negative() { "-nan" } else { "nan" }),
            V::Double(v) => self.push(&format!("{v:?}")),
            V::String(s) | V::ObjectPath(s) | V::Signature(s) => self.quoted(s),
            V::Maybe { value: inner, .. } => {
                if self.pretty {
                    if annotate { self.annotation(value); }
                    let (mut cur, mut n) = (value, 0);
                    while let V::Maybe { value: c, .. } = cur {
                        match c {
                            Some(v) => { n += 1; cur = v; }
                            None => { for _ in 0..n { self.push("just "); } return self.push("nothing"); }
                        }
                    }
                    self.write(cur, false);
                } else {
                    match inner { Some(v) => { self.push("just "); self.write(v, false); } None => self.push("nothing") }
                }
            }
            V::Array { element_type, values } => {
                if self.pretty && matches!(element_type, VariantType::Basic(VariantBasicType::Byte)) && self.pretty_bytes(values) { return; }
                let dict = matches!(element_type, VariantType::DictEntry(_, _));
                if self.pretty && values.is_empty() && annotate { self.annotation(value); }
                self.push(if dict { "{" } else { "[" });
                for (i, v) in values.iter().enumerate() {
                    if i != 0 { self.push(", "); }
                    let sub = self.pretty && annotate && i == 0;
                    match v {
                        V::DictEntry(k, val) if dict => { self.write(k, sub); self.push(": "); self.write(val, sub); }
                        v => self.write(v, sub),
                    }
                }
                self.push(if dict { "}" } else { "]" });
            }
            V::Tuple(vs) => {
                self.push("(");
                for (i, v) in vs.iter().enumerate() {
                    if i != 0 { self.push(", "); }
                    self.write(v, self.pretty && annotate);
                }
                if vs.len() == 1 { self.push(","); }
                self.push(")");
            }
            V::DictEntry(k, v) => {
                let sub = self.pretty && annotate;
                self.push("{"); self.write(k, sub); self.push(", "); self.write(v, sub); self.push("}");
            }
            V::Variant(v) => { self.push("<"); self.write(v, true); self.push(">"); }
        }
    }
}

fn pretty_double(v: f64) -> String {
    if v.is_nan() { return if v.is_sign_negative() { "-nan" } else { "nan" }.to_owned(); }
    if v.is_infinite() { return if v.is_sign_negative() { "-inf" } else { "inf" }.to_owned(); }
    let sci = format!("{v:.16e}");
    let (mant, exp_s) = sci.split_once('e').unwrap();
    let exp: i32 = exp_s.parse().unwrap();
    let (sign, mant) = mant.strip_prefix('-').map_or(("", mant), |s| ("-", s));
    let mut digits: String = mant.chars().filter(|&c| c != '.').collect();
    while digits.len() > 1 && digits.ends_with('0') { digits.pop(); }
    if !(-4..17).contains(&exp) {
        let frac = if digits.len() == 1 { String::new() } else { format!(".{}", &digits[1..]) };
        format!("{sign}{}{frac}e{}{:02}", &digits[..1], if exp < 0 { '-' } else { '+' }, exp.unsigned_abs())
    } else if exp < 0 {
        format!("{sign}0.{}{digits}", "0".repeat((-exp - 1) as usize))
    } else {
        let pt = exp as usize + 1;
        if pt >= digits.len() { format!("{sign}{digits}{}.0", "0".repeat(pt - digits.len())) }
        else { format!("{sign}{}.{}", &digits[..pt], &digits[pt..]) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VariantTextError { pub offset: usize, pub kind: VariantTextErrorKind }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VariantTextErrorKind {
    Depth, EmbeddedNul, UnexpectedToken, UnknownKeyword, UnexpectedEnd, UnterminatedString,
    InvalidEscape, InvalidType, TypeConflict, CannotInfer, InvalidNumber, NumberRange,
    InvalidObjectPath, InvalidSignature, TrailingInput,
}

impl fmt::Display for VariantTextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "variant text at byte {}: {:?}", self.offset, self.kind) }
}
impl std::error::Error for VariantTextError {}
fn err(offset: usize, kind: VariantTextErrorKind) -> VariantTextError { VariantTextError { offset, kind } }

#[derive(Clone)]
enum Pattern {
    Any, Numeric, String, Basic(VariantBasicType), Variant,
    Array(Box<Pattern>), Tuple(Vec<Pattern>), Entry(Box<Pattern>, Box<Pattern>),
    Maybe(Box<Pattern>), Optional(Box<Pattern>),
}

impl Pattern {
    fn exact(k: &VariantType) -> Self {
        match k {
            VariantType::Basic(b) => Self::Basic(*b), VariantType::Variant => Self::Variant,
            VariantType::Array(c) => Self::Array(Box::new(Self::exact(c))),
            VariantType::Maybe(c) => Self::Maybe(Box::new(Self::exact(c))),
            VariantType::Tuple(cs) => Self::Tuple(cs.iter().map(Self::exact).collect()),
            VariantType::DictEntry(k, v) => Self::Entry(Box::new(Self::exact(k)), Box::new(Self::exact(v))),
        }
    }

    fn unify(self, other: Self, off: usize) -> Result<Self, VariantTextError> {
        use Pattern as P;
        Ok(match (self, other) {
            (P::Any, v) | (v, P::Any) => v,
            (P::Optional(a), P::Optional(b)) => P::Optional(Box::new(a.unify(*b, off)?)),
            (P::Optional(a), P::Maybe(b)) | (P::Maybe(b), P::Optional(a)) => P::Maybe(Box::new(P::Optional(a).unify(*b, off)?)),
            (P::Optional(a), b) | (b, P::Optional(a)) => a.unify(b, off)?,
            (P::Maybe(a), P::Maybe(b)) => P::Maybe(Box::new(a.unify(*b, off)?)),
            (P::Numeric, P::Numeric) => P::Numeric,
            (P::Numeric, P::Basic(b)) | (P::Basic(b), P::Numeric) if b.numeric() => P::Basic(b),
            (P::String, P::String) => P::String,
            (P::String, P::Basic(b)) | (P::Basic(b), P::String) if matches!(b, VariantBasicType::String | VariantBasicType::ObjectPath | VariantBasicType::Signature) => P::Basic(b),
            (P::Basic(a), P::Basic(b)) if a == b => P::Basic(a),
            (P::Variant, P::Variant) => P::Variant,
            (P::Array(a), P::Array(b)) => P::Array(Box::new(a.unify(*b, off)?)),
            (P::Tuple(a), P::Tuple(b)) if a.len() == b.len() => P::Tuple(a.into_iter().zip(b).map(|(x, y)| x.unify(y, off)).collect::<Result<_, _>>()?),
            (P::Entry(ak, av), P::Entry(bk, bv)) => P::Entry(Box::new(ak.unify(*bk, off)?), Box::new(av.unify(*bv, off)?)),
            _ => return Err(err(off, VariantTextErrorKind::TypeConflict)),
        })
    }

    fn dict_key(self, off: usize) -> Result<Self, VariantTextError> {
        let k = match self { Self::Optional(k) => *k, k => k };
        match k { Self::Basic(_) | Self::Numeric | Self::String => Ok(k), _ => Err(err(off, VariantTextErrorKind::TypeConflict)) }
    }

    fn resolve(self, off: usize) -> Result<VariantType, VariantTextError> {
        Ok(match self {
            Self::Any => return Err(err(off, VariantTextErrorKind::CannotInfer)),
            Self::Numeric => VariantType::Basic(VariantBasicType::Int32),
            Self::String => VariantType::Basic(VariantBasicType::String),
            Self::Basic(b) => VariantType::Basic(b),
            Self::Variant => VariantType::Variant,
            Self::Optional(c) => return c.resolve(off),
            Self::Array(c) => VariantType::Array(Box::new(c.resolve(off)?)),
            Self::Maybe(c) => VariantType::Maybe(Box::new(c.resolve(off)?)),
            Self::Tuple(cs) => VariantType::Tuple(cs.into_iter().map(|c| c.resolve(off)).collect::<Result<_, _>>()?),
            Self::Entry(k, v) => {
                let k = k.resolve(off)?;
                if !matches!(k, VariantType::Basic(_)) { return Err(err(off, VariantTextErrorKind::TypeConflict)); }
                VariantType::DictEntry(Box::new(k), Box::new(v.resolve(off)?))
            }
        })
    }
}

struct Syntax<'a> { offset: usize, kind: SyntaxKind<'a> }
enum SyntaxKind<'a> {
    Boolean(bool), String(String), Bytes(Vec<u8>), Number(&'a str),
    Array(Vec<Syntax<'a>>), Dictionary(Vec<Syntax<'a>>), Tuple(Vec<Syntax<'a>>),
    Entry(Box<Syntax<'a>>, Box<Syntax<'a>>), Maybe(Option<Box<Syntax<'a>>>),
    Variant(Box<Syntax<'a>>), Annotated(VariantType, Box<Syntax<'a>>),
}

impl Syntax<'_> {
    fn pattern(&self) -> Result<Pattern, VariantTextError> {
        let inner = match &self.kind {
            SyntaxKind::Boolean(_) => Pattern::Basic(VariantBasicType::Boolean),
            SyntaxKind::String(_) => Pattern::String,
            SyntaxKind::Bytes(_) => Pattern::Array(Box::new(Pattern::Basic(VariantBasicType::Byte))),
            SyntaxKind::Number(t) => if num_is_float(t) { Pattern::Basic(VariantBasicType::Double) } else { Pattern::Numeric },
            SyntaxKind::Array(cs) => {
                let mut el = Pattern::Any;
                for c in cs { el = el.unify(c.pattern()?, c.offset)?; }
                Pattern::Array(Box::new(el))
            }
            SyntaxKind::Dictionary(es) => {
                let (mut kp, mut vp) = (Pattern::Any, None);
                for e in es {
                    let SyntaxKind::Entry(k, v) = &e.kind else { return Err(err(e.offset, VariantTextErrorKind::TypeConflict)); };
                    kp = kp.unify(k.pattern()?, k.offset)?;
                    if vp.is_none() { vp = Some(v.pattern()?); }
                }
                if !es.is_empty() { kp = kp.dict_key(self.offset)?; }
                Pattern::Array(Box::new(Pattern::Entry(Box::new(kp), Box::new(vp.unwrap_or(Pattern::Any)))))
            }
            SyntaxKind::Tuple(cs) => Pattern::Tuple(cs.iter().map(Self::pattern).collect::<Result<_, _>>()?),
            SyntaxKind::Entry(k, v) => Pattern::Entry(Box::new(k.pattern()?.dict_key(k.offset)?), Box::new(v.pattern()?)),
            SyntaxKind::Maybe(v) => return Ok(Pattern::Maybe(Box::new(match v { Some(v) => v.pattern()?, None => Pattern::Any }))),
            SyntaxKind::Variant(_) => Pattern::Variant,
            SyntaxKind::Annotated(k, _) => return Ok(Pattern::exact(k)),
        };
        Ok(Pattern::Optional(Box::new(inner)))
    }

    fn convert(self, kind: &VariantType, depth: usize) -> Result<VariantValue, VariantTextError> {
        if depth >= MAX_VARIANT_DEPTH { return Err(err(self.offset, VariantTextErrorKind::Depth)); }
        let (off, syn) = (self.offset, match self.kind { SyntaxKind::Annotated(_, c) => return c.convert(kind, depth + 1), k => k });
        if let VariantType::Maybe(el) = kind {
            let ch = match syn { SyntaxKind::Maybe(c) => c, k => Some(Box::new(Syntax { offset: off, kind: k })) };
            return Ok(VariantValue::Maybe { element_type: (**el).clone(), value: ch.map(|c| c.convert(el, depth + 1).map(Box::new)).transpose()? });
        }
        let mis = || err(off, VariantTextErrorKind::TypeConflict);
        Ok(match (syn, kind) {
            (SyntaxKind::Boolean(b), VariantType::Basic(VariantBasicType::Boolean)) => VariantValue::Boolean(b),
            (SyntaxKind::String(s), VariantType::Basic(VariantBasicType::String)) => VariantValue::String(s),
            (SyntaxKind::String(s), VariantType::Basic(VariantBasicType::ObjectPath)) => {
                if !valid_object_path(&s) { return Err(err(off, VariantTextErrorKind::InvalidObjectPath)); }
                VariantValue::ObjectPath(s)
            }
            (SyntaxKind::String(s), VariantType::Basic(VariantBasicType::Signature)) => {
                if !valid_bus_signature(&s) { return Err(err(off, VariantTextErrorKind::InvalidSignature)); }
                VariantValue::Signature(s)
            }
            (SyntaxKind::Number(t), VariantType::Basic(b)) => parse_number(t, *b, off)?,
            (SyntaxKind::Bytes(bs), VariantType::Array(el)) if **el == VariantType::Basic(VariantBasicType::Byte) =>
                VariantValue::Array { element_type: (**el).clone(), values: bs.into_iter().map(VariantValue::Byte).collect() },
            (SyntaxKind::Dictionary(_), VariantType::Array(el)) if !matches!(el.as_ref(), VariantType::DictEntry(_, _)) => return Err(mis()),
            (SyntaxKind::Array(cs) | SyntaxKind::Dictionary(cs), VariantType::Array(el)) =>
                VariantValue::Array { element_type: (**el).clone(), values: cs.into_iter().map(|c| c.convert(el, depth + 1)).collect::<Result<_, _>>()? },
            (SyntaxKind::Tuple(cs), VariantType::Tuple(ts)) if cs.len() == ts.len() =>
                VariantValue::Tuple(cs.into_iter().zip(ts).map(|(c, t)| c.convert(t, depth + 1)).collect::<Result<_, _>>()?),
            (SyntaxKind::Entry(k, v), VariantType::DictEntry(kt, vt)) =>
                VariantValue::DictEntry(Box::new(k.convert(kt, depth + 1)?), Box::new(v.convert(vt, depth + 1)?)),
            (SyntaxKind::Variant(c), VariantType::Variant) => {
                let ct = c.pattern()?.resolve(c.offset)?;
                VariantValue::Variant(Box::new(c.convert(&ct, depth + 1)?))
            }
            _ => return Err(mis()),
        })
    }
}

struct Parser<'a> { text: &'a str, offset: usize }

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> { self.text.as_bytes().get(self.offset).copied() }
    fn space(&mut self) { while self.peek().is_some_and(vspace) { self.offset += 1; } }
    fn require(&mut self, b: u8) -> Result<(), VariantTextError> {
        self.space();
        if self.peek() != Some(b) { return Err(err(self.offset, VariantTextErrorKind::UnexpectedToken)); }
        self.offset += 1;
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Syntax<'a>, VariantTextError> {
        self.space();
        let off = self.offset;
        if depth >= MAX_VARIANT_DEPTH { return Err(err(off, VariantTextErrorKind::Depth)); }
        let b = self.peek().ok_or_else(|| err(off, VariantTextErrorKind::UnexpectedEnd))?;
        let kind = match b {
            b'@' => {
                self.offset += 1;
                let s = self.offset;
                let mut br = 0usize;
                while let Some(c) = self.peek() {
                    if vspace(c) || b",:>]".contains(&c) { break; }
                    match c { b'(' | b'{' => br += 1, b')' | b'}' if br == 0 => break, b')' | b'}' => br -= 1, _ => {} }
                    self.offset += 1;
                }
                let t = self.text.get(s..self.offset).ok_or_else(|| err(s, VariantTextErrorKind::InvalidType))?;
                let k = VariantType::parse(t).map_err(|mut e| { e.offset += s; e })?;
                SyntaxKind::Annotated(k, Box::new(self.value(depth + 1)?))
            }
            b'\'' | b'"' => SyntaxKind::String(self.string()?),
            b'b' if matches!(self.text.as_bytes().get(off + 1), Some(b'\'' | b'"')) => { self.offset += 1; SyntaxKind::Bytes(self.bytestring()?) }
            b'[' => { self.offset += 1; SyntaxKind::Array(self.sequence(b']', depth + 1)?) }
            b'(' => {
                self.offset += 1;
                let cs = self.sequence(b')', depth + 1)?;
                if cs.len() == 1 && !self.text[..self.offset - 1].trim_end_matches(|c: char| c.is_ascii() && vspace(c as u8)).ends_with(',') {
                    return Err(err(off, VariantTextErrorKind::UnexpectedToken));
                }
                SyntaxKind::Tuple(cs)
            }
            b'{' => return self.dictionary(depth + 1),
            b'<' => { self.offset += 1; let c = self.value(depth + 1)?; self.require(b'>')?; SyntaxKind::Variant(Box::new(c)) }
            b'-' | b'+' | b'.' | b'0'..=b'9' => {
                let s = self.offset;
                while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(&c)) { self.offset += 1; }
                SyntaxKind::Number(&self.text[s..self.offset])
            }
            b'a'..=b'z' => {
                let s = self.offset;
                while self.peek().is_some_and(|c| c.is_ascii_alphanumeric()) { self.offset += 1; }
                let w = &self.text[s..self.offset];
                match w {
                    "true" => SyntaxKind::Boolean(true), "false" => SyntaxKind::Boolean(false),
                    "nothing" => SyntaxKind::Maybe(None), "just" => SyntaxKind::Maybe(Some(Box::new(self.value(depth + 1)?))),
                    _ if VariantBasicType::keyword(w).is_some() =>
                        SyntaxKind::Annotated(VariantType::Basic(VariantBasicType::keyword(w).unwrap()), Box::new(self.value(depth + 1)?)),
                    _ if w.starts_with("inf") || w.starts_with("nan") => SyntaxKind::Number(w),
                    _ => return Err(err(off, VariantTextErrorKind::UnknownKeyword)),
                }
            }
            _ => return Err(err(off, VariantTextErrorKind::UnexpectedToken)),
        };
        Ok(Syntax { offset: off, kind })
    }

    fn sequence(&mut self, close: u8, depth: usize) -> Result<Vec<Syntax<'a>>, VariantTextError> {
        let mut cs = Vec::new();
        self.space();
        if self.peek() == Some(close) { self.offset += 1; return Ok(cs); }
        loop {
            cs.push(self.value(depth)?);
            self.space();
            if self.peek() == Some(close) { self.offset += 1; return Ok(cs); }
            self.require(b',')?;
            self.space();
            if self.peek() == Some(close) {
                if close != b')' || cs.len() != 1 { return Err(err(self.offset, VariantTextErrorKind::UnexpectedToken)); }
                self.offset += 1;
                return Ok(cs);
            }
        }
    }

    fn dictionary(&mut self, depth: usize) -> Result<Syntax<'a>, VariantTextError> {
        let off = self.offset;
        self.offset += 1; self.space();
        if self.peek() == Some(b'}') { self.offset += 1; return Ok(Syntax { offset: off, kind: SyntaxKind::Dictionary(Vec::new()) }); }
        let mut key = self.value(depth)?;
        self.space();
        if self.peek() == Some(b',') {
            self.offset += 1;
            let val = self.value(depth)?;
            self.require(b'}')?;
            return Ok(Syntax { offset: off, kind: SyntaxKind::Entry(Box::new(key), Box::new(val)) });
        }
        let mut es = Vec::new();
        loop {
            self.require(b':')?;
            let val = self.value(depth)?;
            es.push(Syntax { offset: key.offset, kind: SyntaxKind::Entry(Box::new(key), Box::new(val)) });
            self.space();
            if self.peek() == Some(b'}') { self.offset += 1; break; }
            self.require(b',')?;
            key = self.value(depth)?;
        }
        Ok(Syntax { offset: off, kind: SyntaxKind::Dictionary(es) })
    }

    fn string(&mut self) -> Result<String, VariantTextError> {
        let start = self.offset;
        let q = self.peek().ok_or_else(|| err(start, VariantTextErrorKind::UnexpectedEnd))?;
        self.offset += 1;
        let mut out = String::new();
        while let Some(b) = self.peek() {
            if b == q { self.offset += 1; return Ok(out); }
            let mut c = self.text[self.offset..].chars().next().unwrap();
            self.offset += c.len_utf8();
            if c == '\\' {
                c = self.text[self.offset..].chars().next().ok_or_else(|| err(self.offset, VariantTextErrorKind::UnterminatedString))?;
                self.offset += c.len_utf8();
                c = match c {
                    'u' | 'U' => {
                        let d = if c == 'u' { 4 } else { 8 };
                        let end = self.offset.checked_add(d).ok_or_else(|| err(self.offset, VariantTextErrorKind::InvalidEscape))?;
                        let t = self.text.get(self.offset..end).filter(|t| t.bytes().all(|x| x.is_ascii_hexdigit()))
                            .ok_or_else(|| err(self.offset, VariantTextErrorKind::InvalidEscape))?;
                        let v = u32::from_str_radix(t, 16).map_err(|_| err(self.offset, VariantTextErrorKind::InvalidEscape))?;
                        self.offset = end;
                        char::from_u32(v).filter(|&x| x != '\0').ok_or_else(|| err(end - d, VariantTextErrorKind::InvalidEscape))?
                    }
                    'a' => '\u{7}', 'b' => '\u{8}', 'f' => '\u{c}', 'n' => '\n', 'r' => '\r', 't' => '\t', 'v' => '\u{b}',
                    '\n' => continue,
                    c => c,
                };
            }
            out.push(c);
        }
        Err(err(start, VariantTextErrorKind::UnterminatedString))
    }

    fn bytestring(&mut self) -> Result<Vec<u8>, VariantTextError> {
        let start = self.offset;
        let q = self.peek().ok_or_else(|| err(start, VariantTextErrorKind::UnexpectedEnd))?;
        self.offset += 1;
        let mut out = Vec::new();
        while let Some(mut b) = self.peek() {
            self.offset += 1;
            if b == q {
                if let Some(n) = out.iter().position(|&x| x == 0) { out.truncate(n); }
                out.push(0);
                return Ok(out);
            }
            if b == b'\\' {
                b = self.peek().ok_or_else(|| err(self.offset, VariantTextErrorKind::UnterminatedString))?;
                self.offset += 1;
                b = match b {
                    b'a' => 7, b'b' => 8, b'f' => 12, b'n' => b'\n', b'r' => b'\r', b't' => b'\t', b'v' => 11, b'\n' => continue,
                    b'0'..=b'7' => {
                        let mut v = u32::from(b - b'0');
                        for _ in 1..3 {
                            let Some(d @ b'0'..=b'7') = self.peek() else { break; };
                            self.offset += 1;
                            v = v * 8 + u32::from(d - b'0');
                        }
                        (v & 0xff) as u8
                    }
                    b => b,
                };
            }
            out.push(b);
        }
        Err(err(start, VariantTextErrorKind::UnterminatedString))
    }
}

fn vspace(b: u8) -> bool { matches!(b, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r') }
fn num_is_float(t: &str) -> bool { t.contains('.') || (!t.starts_with("0x") && t.contains('e')) || t.contains("inf") || t.contains("nan") }

fn parse_number(text: &str, kind: VariantBasicType, off: usize) -> Result<VariantValue, VariantTextError> {
    use VariantBasicType as B;
    if !kind.numeric() { return Err(err(off, VariantTextErrorKind::TypeConflict)); }
    if kind == B::Double {
        let u = text.strip_prefix(['-', '+']).unwrap_or(text);
        if u.starts_with("0x") || u.starts_with("0X") { return parse_hex_double(text, off).map(VariantValue::Double); }
        let v = text.parse::<f64>().map_err(|_| err(off, VariantTextErrorKind::InvalidNumber))?;
        if v.is_infinite() && !u.eq_ignore_ascii_case("inf") && !u.eq_ignore_ascii_case("infinity") {
            return Err(err(off, VariantTextErrorKind::NumberRange));
        }
        if v.is_subnormal() && !exact_decimal_subnormal(text, v, off)? { return Err(err(off, VariantTextErrorKind::NumberRange)); }
        return Ok(VariantValue::Double(v));
    }
    let neg = text.starts_with('-');
    let u = text.strip_prefix('-').unwrap_or(text);
    let inner_neg = u.starts_with('-');
    let mag_t = u.strip_prefix(['-', '+']).unwrap_or(u);
    let (radix, digits) = if let Some(d) = mag_t.strip_prefix("0x").or_else(|| mag_t.strip_prefix("0X")) { (16, d) }
        else if mag_t.len() > 1 && mag_t.starts_with('0') { (8, mag_t) }
        else { (10, mag_t) };
    if digits.is_empty() && !u.is_empty() { return Err(err(off, VariantTextErrorKind::InvalidNumber)); }
    let (mut mag, mut ovf) = (0u64, false);
    for b in digits.bytes() {
        let Some(d) = char::from(b).to_digit(radix) else {
            return Err(err(off, if ovf { VariantTextErrorKind::NumberRange } else { VariantTextErrorKind::InvalidNumber }));
        };
        match mag.checked_mul(u64::from(radix)).and_then(|v| v.checked_add(u64::from(d))) {
            Some(v) => mag = v, None => ovf = true,
        }
    }
    if ovf { return Err(err(off, VariantTextErrorKind::NumberRange)); }
    if inner_neg { mag = mag.wrapping_neg(); }
    let signed = if neg { -i128::from(mag) } else { i128::from(mag) };
    let rng = |_| err(off, VariantTextErrorKind::NumberRange);
    Ok(match kind {
        B::Byte => VariantValue::Byte(u8::try_from(signed).map_err(rng)?),
        B::Int16 => VariantValue::Int16(i16::try_from(signed).map_err(rng)?),
        B::Uint16 => VariantValue::Uint16(u16::try_from(signed).map_err(rng)?),
        B::Int32 => VariantValue::Int32(i32::try_from(signed).map_err(rng)?),
        B::Uint32 => VariantValue::Uint32(u32::try_from(signed).map_err(rng)?),
        B::Int64 => VariantValue::Int64(i64::try_from(signed).map_err(rng)?),
        B::Uint64 => VariantValue::Uint64(u64::try_from(signed).map_err(rng)?),
        B::Handle => VariantValue::Handle(i32::try_from(signed).map_err(rng)?),
        _ => return Err(err(off, VariantTextErrorKind::TypeConflict)),
    })
}

fn bounded_exp(t: &str, off: usize) -> Result<i64, VariantTextError> {
    let neg = t.starts_with('-');
    let d = t.strip_prefix(['-', '+']).unwrap_or(t);
    if d.is_empty() || !d.bytes().all(|b| b.is_ascii_digit()) { return Err(err(off, VariantTextErrorKind::InvalidNumber)); }
    let mag = d.bytes().fold(0i64, |m, b| m.saturating_mul(10).saturating_add(i64::from(b - b'0')).min(EXP_CLAMP));
    Ok(if neg { -mag } else { mag })
}

fn parse_hex_double(text: &str, off: usize) -> Result<f64, VariantTextError> {
    let neg = text.starts_with('-');
    let u = text.strip_prefix(['-', '+']).unwrap_or(text);
    let body = u.strip_prefix("0x").or_else(|| u.strip_prefix("0X")).ok_or_else(|| err(off, VariantTextErrorKind::InvalidNumber))?;
    let pfx = text.len() - body.len();
    let (mant, exp) = match body.bytes().position(|b| matches!(b, b'p' | b'P')) {
        Some(at) => (&body[..at], bounded_exp(&body[at + 1..], off + pfx + at + 1)?),
        None => (body, 0),
    };
    let (mut digits, mut int_d, mut first) = (0usize, None, None);
    for (at, b) in mant.bytes().enumerate() {
        if b == b'.' {
            if int_d.replace(digits).is_some() { return Err(err(off + pfx + at, VariantTextErrorKind::InvalidNumber)); }
            continue;
        }
        let v = char::from(b).to_digit(16).ok_or_else(|| err(off + pfx + at, VariantTextErrorKind::InvalidNumber))?;
        if v != 0 && first.is_none() { first = Some((digits, 32 - v.leading_zeros())); }
        digits += 1;
    }
    if digits == 0 { return Err(err(off, VariantTextErrorKind::InvalidNumber)); }
    let sign = if neg { DOUBLE_SIGN_MASK } else { 0 };
    let Some((fd, fb)) = first else { return Ok(f64::from_bits(sign)); };
    let mut high = exp + 4 * (int_d.unwrap_or(digits) as i64 - fd as i64 - 1) + i64::from(fb) - 1;
    if high > i64::from(DOUBLE_MAX_EXP) { return Err(err(off, VariantTextErrorKind::NumberRange)); }
    if high < i64::from(DOUBLE_MIN_SUBNORMAL) - 1 { return Ok(f64::from_bits(sign)); }
    let normal = high >= i64::from(DOUBLE_MIN_NORMAL);
    let keep = if normal { 53 } else { (high - i64::from(DOUBLE_MIN_SUBNORMAL) + 1) as usize };
    let (mut sig, mut seen, mut started, mut guard, mut sticky) = (0u64, 0usize, false, false, false);
    for b in mant.bytes().filter(|&b| b != b'.') {
        let d = char::from(b).to_digit(16).unwrap();
        for sh in (0..4).rev() {
            let bit = d & (1 << sh) != 0;
            if !started && !bit { continue; }
            started = true;
            if seen < keep { sig = (sig << 1) | u64::from(bit); }
            else if seen == keep { guard = bit; }
            else { sticky |= bit; }
            seen += 1;
        }
    }
    if seen < keep { sig <<= keep - seen; }
    if guard && (sticky || sig & 1 != 0) { sig += 1; }
    if !normal {
        if sig != 0 && sig <= DOUBLE_FRAC_MASK && (guard || sticky) { return Err(err(off, VariantTextErrorKind::NumberRange)); }
        return Ok(f64::from_bits(sign | sig));
    }
    if sig == 1u64 << 53 { sig >>= 1; high += 1; }
    if high > i64::from(DOUBLE_MAX_EXP) { return Err(err(off, VariantTextErrorKind::NumberRange)); }
    Ok(f64::from_bits(sign | (((high + i64::from(DOUBLE_MAX_EXP)) as u64) << DOUBLE_FRAC_BITS) | (sig & DOUBLE_FRAC_MASK)))
}

fn exact_decimal_subnormal(text: &str, value: f64, off: usize) -> Result<bool, VariantTextError> {
    let u = text.strip_prefix(['-', '+']).unwrap_or(text);
    let sb = text.len() - u.len();
    let (mant, exp) = match u.bytes().position(|b| matches!(b, b'e' | b'E')) {
        Some(at) => (&u[..at], bounded_exp(&u[at + 1..], off + sb + at + 1)?),
        None => (u, 0),
    };
    let (mut frac, mut after, mut lead, mut sig, mut trail) = (0i64, false, 0usize, 0usize, 0usize);
    for b in mant.bytes() {
        if b == b'.' { after = true; continue; }
        if after { frac += 1; }
        if sig == 0 && b == b'0' { lead += 1; continue; }
        sig += 1;
        trail = if b == b'0' { trail + 1 } else { 0 };
    }
    let coeff = value.to_bits() & DOUBLE_FRAC_MASK;
    let twos = coeff.trailing_zeros();
    let power = -DOUBLE_MIN_SUBNORMAL - twos as i32;
    if exp - frac + trail as i64 != -i64::from(power) { return Ok(false); }
    let (mut c, mut dec) = (coeff >> twos, Vec::new());
    while c != 0 { dec.push((c % 10) as u8); c /= 10; }
    for _ in 0..power {
        let mut carry = 0u16;
        for d in &mut dec { let p = u16::from(*d) * 5 + carry; *d = (p % 10) as u8; carry = p / 10; }
        if carry != 0 { dec.push(carry as u8); }
    }
    let sig = sig - trail;
    Ok(sig == dec.len() && mant.bytes().filter(|&b| b != b'.').skip(lead).take(sig).zip(dec.iter().rev()).all(|(b, &d)| b - b'0' == d))
}

fn valid_object_path(t: &str) -> bool {
    t == "/" || t.strip_prefix('/').is_some_and(|tail| !tail.is_empty() && tail.split('/').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')))
}

fn valid_bus_signature(t: &str) -> bool {
    if !t.bytes().all(|b| b"ybnqiuxthdvasog(){}".contains(&b)) { return false; }
    let mut off = 0;
    while off < t.len() { if parse_type(t.as_bytes(), &mut off, 0).is_err() { return false; } }
    true
}
