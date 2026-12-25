//! GDK RGBA values, profile-tagged sRGB/Display P3 conversion, CSS/GDK color parsing, and HSV.

use crate::gdk_values::GdkColor;
use crate::surface::{MAX_COLOR_CHANNEL, RgbaPixel};
use std::fmt;

type Matrix = [[f64; 3]; 3];

const SRGB_TO_XYZ: Matrix = [
    [506752.0 / 1228815.0, 87881.0 / 245763.0, 12673.0 / 70218.0],
    [87098.0 / 409605.0, 175762.0 / 245763.0, 12673.0 / 175545.0],
    [7918.0 / 409605.0, 87881.0 / 737289.0, 1001167.0 / 1053270.0],
];
const XYZ_TO_SRGB: Matrix = [
    [12831.0 / 3959.0, -329.0 / 214.0, -1974.0 / 3959.0],
    [-851781.0 / 878810.0, 1648619.0 / 878810.0, 36519.0 / 878810.0],
    [705.0 / 12673.0, -2585.0 / 12673.0, 705.0 / 667.0],
];
const P3_TO_XYZ: Matrix = [
    [608311.0 / 1250200.0, 189793.0 / 714400.0, 198249.0 / 1000160.0],
    [35783.0 / 156275.0, 247089.0 / 357200.0, 198249.0 / 2500400.0],
    [0.0, 32229.0 / 714400.0, 5220557.0 / 5000800.0],
];
const XYZ_TO_P3: Matrix = [
    [446124.0 / 178915.0, -333277.0 / 357830.0, -72051.0 / 178915.0],
    [-14852.0 / 17905.0, 63121.0 / 35810.0, 423.0 / 17905.0],
    [11844.0 / 330415.0, -50337.0 / 660830.0, 316169.0 / 330415.0],
];
const D65_TO_D50: Matrix = [
    [1.0479297925449969, 0.022946870601609652, -0.05019226628920524],
    [0.02962780877005599, 0.9904344267538799, -0.017073799063418826],
    [-0.009243040646204504, 0.015055191490298152, 0.7518742814281371],
];
const D50_TO_D65: Matrix = [
    [0.955473421488075, -0.02309845494876471, 0.06325924320057072],
    [-0.0283697093338637, 1.0099953980813041, 0.021041441191917323],
    [0.012314014864481998, -0.020507649298898964, 1.330365926242124],
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RgbProfile { #[default] Srgb, DisplayP3 }

impl RgbProfile {
    fn to_xyz(self) -> Matrix { match self { Self::Srgb => SRGB_TO_XYZ, Self::DisplayP3 => P3_TO_XYZ } }
    fn from_xyz(self) -> Matrix { match self { Self::Srgb => XYZ_TO_SRGB, Self::DisplayP3 => XYZ_TO_P3 } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColorError;
impl fmt::Display for ColorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("color input is outside its supported finite range") }
}
impl std::error::Error for ColorError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ColorParseError { pub kind: ColorParseErrorKind, pub offset: usize }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColorParseErrorKind { EmbeddedNul, Syntax, NumberRange }

impl fmt::Display for ColorParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "numeric color {:?} at byte {}", self.kind, self.offset) }
}
impl std::error::Error for ColorParseError {}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfiledColor { channels: [f64; 3], alpha: f64, profile: RgbProfile }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorConversion { pub color: ProfiledColor, pub gamut_clipped: bool }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GdkRgba { pub red: f64, pub green: f64, pub blue: f64, pub alpha: f64 }

impl GdkRgba {
    pub const fn new(red: f64, green: f64, blue: f64, alpha: f64) -> Self { Self { red, green, blue, alpha } }
    pub fn copy(&self) -> Box<Self> { Box::new(*self) }
    pub fn free(color: Box<Self>) { drop(color); }
    pub fn equal(&self, other: &Self) -> bool { self == other }

    pub fn hash(&self) -> Result<u32, ColorError> {
        let q = |v: f64| {
            let v = (v * 65535.0).trunc();
            (v.is_finite() && (0.0..=f64::from(u32::MAX)).contains(&v)).then_some(v as u32).ok_or(ColorError)
        };
        Ok(q(self.red)?.wrapping_add(q(self.green)? << 11).wrapping_add(q(self.blue)? << 22).wrapping_add(q(self.alpha)? >> 6))
    }

    pub fn to_string(&self) -> Result<String, ColorError> {
        if [self.red, self.green, self.blue].into_iter().any(f64::is_nan) { return Err(ColorError); }
        let q = |v: f64| (0.5 + v.clamp(0.0, 1.0) * 255.0) as u8;
        let (r, g, b) = (q(self.red), q(self.green), q(self.blue));
        if self.alpha > 0.999 { Ok(format!("rgb({r},{g},{b})")) }
        else { Ok(format!("rgba({r},{g},{b},{})", format_ascii_general(self.alpha.clamp(0.0, 1.0), 6))) }
    }

    pub fn parse(input: &str) -> Result<Self, ColorParseError> {
        check_input(input)?;
        let has_alpha = if input.starts_with("rgba") { true }
            else if input.starts_with("rgb") { false }
            else {
                let c = GdkColor::parse(input).map_err(|_| ColorParseError { kind: ColorParseErrorKind::Syntax, offset: 0 })?;
                return Ok(Self::new(f64::from(c.red) / 65535.0, f64::from(c.green) / 65535.0, f64::from(c.blue) / 65535.0, 1.0));
            };
        let mut p = ColorFnParser { input, pos: if has_alpha { 4 } else { 3 }, gdk: true };
        let ([r, g, b], a) = p.body(has_alpha)?;
        Ok(Self::new(r, g, b, a))
    }

    pub(crate) fn to_profiled(self, profile: RgbProfile) -> Result<ProfiledColor, ColorError> {
        ProfiledColor::new([self.red, self.green, self.blue], self.alpha, profile)
    }
}

pub(crate) fn ascii_fixed_to_string(v: f64, prec: usize, sep: &str) -> String {
    if v.is_nan() { return nan_str(v); }
    let s = format!("{v:.prec$}");
    if sep == "." { s } else { s.replacen('.', sep, 1) }
}

fn nan_str(v: f64) -> String { if v.is_sign_negative() { "-nan" } else { "nan" }.to_owned() }

fn format_ascii_general(v: f64, sig: usize) -> String {
    if v.is_nan() { return nan_str(v); }
    if v.is_infinite() { return if v.is_sign_negative() { "-inf" } else { "inf" }.to_owned(); }
    let sci = format!("{:.*e}", sig - 1, v);
    let (mant, exp_s) = sci.split_once('e').unwrap();
    let exp: i32 = exp_s.parse().unwrap();
    let mant = if mant.contains('.') { mant.trim_end_matches('0').trim_end_matches('.') } else { mant };
    if exp < -4 || exp >= sig as i32 { return format!("{mant}e{exp:+03}"); }
    let digits: String = mant.bytes().filter(u8::is_ascii_digit).map(char::from).collect();
    let mut out = String::new();
    if v.is_sign_negative() { out.push('-'); }
    let dp = exp + 1;
    if dp <= 0 { out.push_str("0."); out.push_str(&"0".repeat((-dp) as usize)); out.push_str(&digits); }
    else if dp as usize >= digits.len() { out.push_str(&digits); out.push_str(&"0".repeat(dp as usize - digits.len())); }
    else { let (i, f) = digits.split_at(dp as usize); out.push_str(i); out.push('.'); out.push_str(f); }
    out
}

fn check_input(input: &str) -> Result<(), ColorParseError> {
    match input.bytes().position(|b| b == 0) {
        Some(offset) => Err(ColorParseError { kind: ColorParseErrorKind::EmbeddedNul, offset }),
        None => Ok(()),
    }
}

impl ProfiledColor {
    pub(crate) fn parse_rgb_function(input: &str, profile: RgbProfile) -> Result<Self, ColorParseError> {
        check_input(input)?;
        let mut p = ColorFnParser { input, pos: 0, gdk: false };
        p.ws();
        let rem = &input[p.pos..];
        let has_alpha = if rem.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("rgba")) { p.pos += 4; true }
            else if rem.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("rgb")) { p.pos += 3; false }
            else { return Err(p.err(ColorParseErrorKind::Syntax)); };
        let (channels, alpha) = p.body(has_alpha)?;
        Ok(Self { channels, alpha, profile })
    }

    pub fn new(channels: [f64; 3], alpha: f64, profile: RgbProfile) -> Result<Self, ColorError> {
        if channels.into_iter().chain([alpha]).any(|v| !v.is_finite() || !(0.0..=1.0).contains(&v)) { return Err(ColorError); }
        Ok(Self { channels, alpha, profile })
    }

    pub fn from_pixel(px: RgbaPixel, profile: RgbProfile) -> Self {
        let u = |c| f64::from(c) / f64::from(MAX_COLOR_CHANNEL);
        Self { channels: [u(px.red), u(px.green), u(px.blue)], alpha: u(px.alpha), profile }
    }

    pub const fn channels(self) -> [f64; 3] { self.channels }
    pub const fn alpha(self) -> f64 { self.alpha }
    pub const fn profile(self) -> RgbProfile { self.profile }

    pub fn to_xyz_d50(self) -> [f64; 3] { mul(D65_TO_D50, mul(self.profile.to_xyz(), self.linear_in(self.profile))) }

    pub(crate) fn from_xyz_d50(xyz: [f64; 3], alpha: f64, profile: RgbProfile) -> Result<ColorConversion, ColorError> {
        if xyz.iter().any(|v| !v.is_finite()) || !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) { return Err(ColorError); }
        let lin = mul(profile.from_xyz(), mul(D50_TO_D65, xyz));
        if lin.iter().any(|v| !v.is_finite()) { return Err(ColorError); }
        Ok(Self::encode_output(lin, alpha, profile))
    }

    pub fn to_pixel(self) -> RgbaPixel {
        let b = |v: f64| (v * f64::from(MAX_COLOR_CHANNEL)).round() as u8;
        let [r, g, bl] = self.channels.map(b);
        RgbaPixel::new(r, g, bl, b(self.alpha))
    }

    pub fn convert(self, output: RgbProfile) -> ColorConversion {
        if self.profile == output { return ColorConversion { color: self, gamut_clipped: false }; }
        Self::encode_output(self.linear_in(output), self.alpha, output)
    }

    pub fn source_over(self, dst: Self, output: RgbProfile) -> ColorConversion {
        if self.alpha == 0.0 { return dst.convert(output); }
        if self.alpha == 1.0 { return self.convert(output); }
        let dw = dst.alpha * (1.0 - self.alpha);
        let a = self.alpha + dw;
        let (sw, tw) = (self.alpha / a, dw / a);
        let (s, t) = (self.linear_in(output), dst.linear_in(output));
        Self::encode_output(std::array::from_fn(|i| s[i] * sw + t[i] * tw), a, output)
    }

    fn decode_ch(v: f64) -> f64 { if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }

    pub(crate) fn linear_pixel(px: RgbaPixel) -> [f64; 3] {
        static LIN: std::sync::LazyLock<[f64; 256]> = std::sync::LazyLock::new(|| std::array::from_fn(|i| ProfiledColor::decode_ch(i as f64 / 255.0)));
        [px.red, px.green, px.blue].map(|v| LIN[usize::from(v)])
    }

    pub(crate) fn linear_in(self, output: RgbProfile) -> [f64; 3] {
        let lin = self.channels.map(Self::decode_ch);
        if self.profile == output { lin } else { mul(output.from_xyz(), mul(self.profile.to_xyz(), lin)) }
    }

    pub(crate) fn encode_output(linear: [f64; 3], alpha: f64, profile: RgbProfile) -> ColorConversion {
        let gamut_clipped = linear.iter().any(|&v| v < -1e-12 || v > 1.0 + 1e-12);
        let channels = linear.map(|v| {
            let v = v.clamp(0.0, 1.0);
            (if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }).clamp(0.0, 1.0)
        });
        ColorConversion { color: Self { channels, alpha, profile }, gamut_clipped }
    }
}

#[derive(Default)]
struct BinSig { prefix: u64, total_bits: usize, sticky: bool }

impl BinSig {
    fn push(&mut self, d: u8) {
        let bits = if self.total_bits == 0 { (8 - d.leading_zeros()) as usize } else { 4 };
        let take = bits.min(54 - self.total_bits.min(54));
        let disc = bits - take;
        self.prefix = (self.prefix << take) | (u64::from(d) >> disc);
        self.sticky |= u64::from(d) & ((1u64 << disc) - 1) != 0;
        self.total_bits += bits;
    }

    fn round_to(&self, bits: usize) -> (u64, bool) {
        if self.total_bits <= bits { return (self.prefix << (bits - self.total_bits), false); }
        let disc = self.total_bits.min(54) - bits;
        let trunc = self.prefix >> disc;
        let guard = self.prefix & (1u64 << (disc - 1)) != 0;
        let sticky = self.sticky || self.prefix & ((1u64 << (disc - 1)) - 1) != 0;
        (trunc + u64::from(guard && (sticky || trunc & 1 != 0)), guard || sticky)
    }

    fn to_f64(&self, exp: i32, frac_d: usize, neg: bool, reject_range: bool) -> Option<f64> {
        let mut exp = i64::from(exp) - (frac_d * 4) as i64 + self.total_bits as i64 - 1;
        let sign = u64::from(neg) << 63;
        let inf = if neg { f64::NEG_INFINITY } else { f64::INFINITY };
        if self.total_bits == 0 { return Some(f64::from_bits(sign)); }
        if exp > 1023 { return (!reject_range).then_some(inf); }
        if exp < -1075 { return (!reject_range).then_some(f64::from_bits(sign)); }
        let (norm_b, _) = self.round_to(53);
        if exp < -1022 {
            let (sub_b, inexact) = self.round_to((exp + 1075) as usize);
            let tiny = exp != -1023 || norm_b != (1u64 << 53);
            if reject_range && tiny && inexact { return None; }
            return Some(f64::from_bits(sign | sub_b));
        }
        let mut sig = norm_b;
        if sig == 1u64 << 53 { sig >>= 1; exp += 1; if exp > 1023 { return (!reject_range).then_some(inf); } }
        Some(f64::from_bits(sign | (((exp + 1023) as u64) << 52) | (sig & ((1u64 << 52) - 1))))
    }
}

fn hex_digit(b: u8) -> Option<u8> {
    match b { b'0'..=b'9' => Some(b - b'0'), b'a'..=b'f' => Some(b - b'a' + 10), b'A'..=b'F' => Some(b - b'A' + 10), _ => None }
}

struct ColorFnParser<'a> { input: &'a str, pos: usize, gdk: bool }

impl ColorFnParser<'_> {
    fn cur(&self) -> Option<u8> { self.input.as_bytes().get(self.pos).copied() }
    fn ws(&mut self) { while self.cur().is_some_and(|b| b.is_ascii_whitespace()) { self.pos += 1; } }
    fn sep(&mut self) { if self.gdk { while self.cur() == Some(b' ') { self.pos += 1; } } else { self.ws(); } }
    fn err(&self, kind: ColorParseErrorKind) -> ColorParseError { ColorParseError { kind, offset: self.pos } }

    fn expect(&mut self, tok: u8) -> Result<(), ColorParseError> {
        self.sep();
        if self.cur() != Some(tok) { return Err(self.err(ColorParseErrorKind::Syntax)); }
        self.pos += 1;
        Ok(())
    }

    fn body(&mut self, has_alpha: bool) -> Result<([f64; 3], f64), ColorParseError> {
        self.expect(b'(')?;
        let mut ch = [0.0; 3];
        for i in 0..3 {
            let n = self.fn_num()?;
            self.sep();
            let scale = if self.cur() == Some(b'%') { self.pos += 1; 100.0 } else { 255.0 };
            ch[i] = (n / scale).clamp(0.0, 1.0);
            if i < 2 { self.expect(b',')?; }
        }
        let a = if has_alpha { self.expect(b',')?; self.fn_num()?.clamp(0.0, 1.0) } else { 1.0 };
        self.expect(b')')?;
        self.sep();
        if self.pos != self.input.len() { return Err(self.err(ColorParseErrorKind::Syntax)); }
        Ok((ch, a))
    }

    fn fn_num(&mut self) -> Result<f64, ColorParseError> {
        if !self.gdk { return self.dec_num(); }
        self.ws();
        let s = self.pos;
        let neg = self.cur() == Some(b'-');
        let sb = usize::from(matches!(self.cur(), Some(b'+' | b'-')));
        if self.input.as_bytes().get(s + sb..).is_some_and(|b| b.starts_with(b"0x") || b.starts_with(b"0X")) {
            self.hex_num(s, sb, neg, false)
        } else { self.dec_num() }
    }

    fn hex_num(&mut self, start: usize, sb: usize, neg: bool, prefix: bool) -> Result<f64, ColorParseError> {
        self.pos = start + sb + 2;
        let mut sig = BinSig::default();
        let is = self.pos;
        while let Some(d) = self.cur().and_then(hex_digit) { sig.push(d); self.pos += 1; }
        let id = self.pos - is;
        let mut fd = 0;
        if self.cur() == Some(b'.') {
            self.pos += 1;
            let fs = self.pos;
            while let Some(d) = self.cur().and_then(hex_digit) { sig.push(d); self.pos += 1; }
            fd = self.pos - fs;
        }
        if id + fd == 0 { return Err(ColorParseError { kind: ColorParseErrorKind::Syntax, offset: start }); }
        let mut exp = 0i32;
        if matches!(self.cur(), Some(b'p' | b'P')) {
            let mark = self.pos;
            self.pos += 1;
            let nexp = self.cur() == Some(b'-');
            if matches!(self.cur(), Some(b'+' | b'-')) { self.pos += 1; }
            let es = self.pos;
            while let Some(d @ b'0'..=b'9') = self.cur() { exp = exp.saturating_mul(10).saturating_add(i32::from(d - b'0')); self.pos += 1; }
            if self.pos == es { if prefix { self.pos = mark; } else { return Err(self.err(ColorParseErrorKind::Syntax)); } }
            if nexp { exp = -exp; }
        }
        sig.to_f64(exp, fd, neg, !prefix).ok_or(ColorParseError { kind: ColorParseErrorKind::NumberRange, offset: start })
    }

    fn digits(&mut self) -> (usize, bool) {
        let (s, mut nz) = (self.pos, false);
        while let Some(b @ b'0'..=b'9') = self.cur() { nz |= b != b'0'; self.pos += 1; }
        (self.pos - s, nz)
    }

    fn dec_num(&mut self) -> Result<f64, ColorParseError> {
        self.ws();
        let s = self.pos;
        if matches!(self.cur(), Some(b'+' | b'-')) { self.pos += 1; }
        let (i, inz) = self.digits();
        let (f, fnz) = if self.cur() == Some(b'.') { self.pos += 1; self.digits() } else { (0, false) };
        if i + f == 0 { return Err(ColorParseError { kind: ColorParseErrorKind::Syntax, offset: s }); }
        if matches!(self.cur(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.cur(), Some(b'+' | b'-')) { self.pos += 1; }
            if self.digits().0 == 0 { return Err(self.err(ColorParseErrorKind::Syntax)); }
        }
        let rng = ColorParseError { kind: ColorParseErrorKind::NumberRange, offset: s };
        let n = self.input[s..self.pos].parse::<f64>().map_err(|_| rng)?;
        if !n.is_finite() || (n != 0.0 && n.abs() < f64::MIN_POSITIVE) || (n == 0.0 && (inz || fnz)) { return Err(rng); }
        Ok(n)
    }
}

pub fn ascii_double_prefix(input: &str) -> Option<(f64, usize)> {
    let mut p = ColorFnParser { input, pos: 0, gdk: false };
    p.ws();
    let s = p.pos;
    let neg = p.cur() == Some(b'-');
    let sb = usize::from(matches!(p.cur(), Some(b'+' | b'-')));
    let us = s + sb;
    let u = input.get(us..)?;
    for sp in ["infinity", "inf", "nan"] {
        if u.get(..sp.len()).is_some_and(|t| t.eq_ignore_ascii_case(sp)) {
            let mut end = us + sp.len();
            let v = if sp == "nan" {
                if input.as_bytes().get(end) == Some(&b'(') {
                    let tail = &input[end + 1..];
                    if let Some(c) = tail.find(')') && tail[..c].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') { end += c + 2; }
                }
                if neg { -f64::NAN } else { f64::NAN }
            } else if neg { f64::NEG_INFINITY } else { f64::INFINITY };
            return Some((v, end));
        }
    }
    if u.starts_with("0x") || u.starts_with("0X") {
        let d = &u[2..];
        if d.as_bytes().first().is_some_and(u8::is_ascii_hexdigit)
            || d.strip_prefix('.').is_some_and(|t| t.as_bytes().first().is_some_and(u8::is_ascii_hexdigit))
        {
            return Some((p.hex_num(s, sb, neg, true).ok()?, p.pos));
        }
    }
    p.pos = us;
    let mut d = p.digits().0;
    if p.cur() == Some(b'.') { p.pos += 1; d += p.digits().0; }
    if d == 0 { return None; }
    if matches!(p.cur(), Some(b'e' | b'E')) {
        let mark = p.pos;
        p.pos += 1;
        if matches!(p.cur(), Some(b'+' | b'-')) { p.pos += 1; }
        if p.digits().0 == 0 { p.pos = mark; }
    }
    Some((input[s..p.pos].parse::<f64>().ok()?, p.pos))
}

fn mul(m: Matrix, c: [f64; 3]) -> [f64; 3] { m.map(|r| r[0] * c[0] + r[1] * c[1] + r[2] * c[2]) }

pub(crate) fn linear_to_xyz_d50_matrix(profile: RgbProfile) -> Matrix {
    let b = profile.to_xyz();
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| D65_TO_D50[r][k] * b[k][c]).sum()))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct HsvColor { pub hue: f64, pub saturation: f64, pub value: f64 }

pub(crate) fn rgb_to_hsv(r: f64, g: f64, b: f64) -> Result<HsvColor, ColorError> {
    if [r, g, b].iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v)) { return Err(ColorError); }
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    let d = hi - lo;
    let s = if hi == 0.0 { 0.0 } else { d / hi };
    let h = if d == 0.0 { 0.0 } else {
        let sec = if hi == r { (g - b) / d } else if hi == g { 2.0 + (b - r) / d } else { 4.0 + (r - g) / d };
        (sec / 6.0).rem_euclid(1.0)
    };
    Ok(HsvColor { hue: h, saturation: s, value: hi })
}

pub(crate) fn hsv_to_rgb(c: HsvColor) -> Result<[f64; 3], ColorError> {
    if [c.hue, c.saturation, c.value].iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v)) { return Err(ColorError); }
    let sec = (c.hue % 1.0) * 6.0;
    let f = sec.fract();
    let (lo, dec, inc) = (c.value * (1.0 - c.saturation), c.value * (1.0 - c.saturation * f), c.value * (1.0 - c.saturation * (1.0 - f)));
    Ok(match sec as u32 {
        0 => [c.value, inc, lo], 1 => [dec, c.value, lo], 2 => [lo, c.value, inc],
        3 => [lo, dec, c.value], 4 => [inc, lo, c.value], _ => [c.value, lo, dec],
    })
}
