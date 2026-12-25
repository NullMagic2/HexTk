//! Bounded ICC v2/v4 RGB display matrix/TRC profile parser and D50 PCS color conversion.

use crate::color::{ColorConversion, ProfiledColor, RgbProfile};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::fs::File;
use std::io::Read;
use std::path::Path;

pub const MAX_ICC_PROFILE_BYTES: usize = 16 * 1024 * 1024;
pub(crate) const MAX_ICC_TAGS: usize = 256;
pub const MAX_ICC_CURVE_SAMPLES: usize = 4096;
pub const MAX_ICC_CPU_INVERSE_WORK: u64 = 128 * 1024 * 1024;

const D50: [f64; 3] = [0.9642, 1.0, 0.8249];
const PARA_COUNTS: [usize; 5] = [1, 3, 4, 5, 7];
type Matrix = [[f64; 3]; 3];

pub type IccError = ToolkitError;

fn err(kind: ErrorKind, msg: &'static str) -> IccError { ToolkitError::new(ErrorDomain::Widget, kind, msg) }
fn malformed() -> IccError { err(ErrorKind::InvalidArgument, "icc: malformed") }
fn inv_curve() -> IccError { err(ErrorKind::InvalidArgument, "icc: invalid curve") }
fn unsup_xform() -> IccError { err(ErrorKind::Unsupported, "icc: unsupported transform") }

#[derive(Clone, Debug)]
enum Curve { Linear, Gamma(f64), Sampled(Vec<f64>), Parametric { kind: usize, params: [f64; 7] } }

impl Curve {
    fn decode(&self, v: f64) -> f64 {
        match self {
            Self::Linear => v,
            Self::Gamma(g) => v.powf(*g),
            Self::Sampled(s) => {
                let p = v * (s.len() - 1) as f64;
                let l = (p.floor() as usize).min(s.len() - 1);
                let r = (l + 1).min(s.len() - 1);
                s[l] + (s[r] - s[l]) * (p - l as f64)
            }
            Self::Parametric { kind, params } => parametric_value(*kind, *params, v),
        }
    }

    fn encode(&self, v: f64) -> f64 {
        match self {
            Self::Linear => v,
            Self::Gamma(g) => v.powf(1.0 / g),
            Self::Sampled(s) => {
                let r = s.partition_point(|&x| x < v);
                if r == 0 { return 0.0; }
                if r >= s.len() { return 1.0; }
                let (l, span) = (r - 1, s[r] - s[r - 1]);
                let frac = if span > 0.0 { (v - s[l]) / span } else { 0.0 };
                (l as f64 + frac) / (s.len() - 1) as f64
            }
            Self::Parametric { .. } => {
                if v <= self.decode(0.0) { return 0.0; }
                if v >= self.decode(1.0) { return 1.0; }
                let (mut lo, mut hi) = (0.0, 1.0);
                for _ in 0..48 {
                    let mid = (lo + hi) / 2.0;
                    if self.decode(mid) < v { lo = mid; } else { hi = mid; }
                }
                hi
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct IccProfile { version_major: u8, to_xyz: Matrix, from_xyz: Matrix, curves: [Curve; 3] }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IccInverseWork { pub channels: [u64; 3], pub per_pixel: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IccInverseWorkAdmission { pub pixels: u64, pub per_pixel: u64, pub total: u64 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IccConversion { pub channels: [f64; 3], pub gamut_clipped: bool }

impl IccProfile {
    pub fn inverse_work(&self) -> IccInverseWork {
        let channels = std::array::from_fn(|i| match &self.curves[i] {
            Curve::Linear | Curve::Gamma(_) => 3,
            Curve::Sampled(s) => 4 + u64::from(usize::BITS - s.len().leading_zeros()),
            Curve::Parametric { .. } => 52,
        });
        IccInverseWork { per_pixel: channels.iter().sum(), channels }
    }

    pub fn admit_inverse_work(&self, pixels: u64) -> Result<IccInverseWorkAdmission, IccError> {
        let per_pixel = self.inverse_work().per_pixel;
        let total = per_pixel.saturating_mul(pixels);
        if total > MAX_ICC_CPU_INVERSE_WORK {
            return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::Overflow, format!("icc: work limit (required={total:?}, limit={MAX_ICC_CPU_INVERSE_WORK:?})")));
        }
        Ok(IccInverseWorkAdmission { pixels, per_pixel, total })
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, IccError> {
        let io_err = |e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Io, format!("icc: io: {e:?}"));
        let mut bytes = Vec::new();
        File::open(path).map_err(io_err)?.take((MAX_ICC_PROFILE_BYTES + 1) as u64).read_to_end(&mut bytes).map_err(io_err)?;
        Self::parse(&bytes)
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, IccError> {
        if bytes.len() < 132 || bytes.len() > MAX_ICC_PROFILE_BYTES || u32_at(bytes, 0)? as usize != bytes.len() {
            return Err(err(ErrorKind::InvalidGeometry, "icc: invalid size"));
        }
        if bytes.get(36..40) != Some(b"acsp") || bytes[100..128].iter().any(|&b| b != 0) { return Err(malformed()); }
        let version_major = bytes[8];
        if !matches!(version_major, 2 | 4) || bytes.get(12..24) != Some(b"mntrRGB XYZ ") {
            return Err(err(ErrorKind::Unsupported, "icc: unsupported profile"));
        }
        for (i, &w) in D50.iter().enumerate() {
            if (fixed_at(bytes, 68 + i * 4)? - w).abs() > 0.001 {
                return Err(err(ErrorKind::Unsupported, "icc: unsupported profile"));
            }
        }
        let count = u32_at(bytes, 128)? as usize;
        if count == 0 || count > MAX_ICC_TAGS { return Err(malformed()); }
        let table_end = 132 + count * 12;
        if table_end > bytes.len() { return Err(malformed()); }
        let mut tags: Vec<([u8; 4], usize, usize)> = Vec::with_capacity(count);
        for i in 0..count {
            let off = 132 + i * 12;
            let sig = sig_at(bytes, off)?;
            let (start, size) = (u32_at(bytes, off + 4)? as usize, u32_at(bytes, off + 8)? as usize);
            let end = start.checked_add(size).ok_or_else(malformed)?;
            if start < table_end || start % 4 != 0 || size < 8 || end > bytes.len()
                || tags.iter().any(|&(s, ts, te)| s == sig || (start < te && end > ts && (start != ts || end != te)))
            {
                return Err(malformed());
            }
            if matches!(&sig, b"A2B0" | b"A2B1" | b"A2B2" | b"B2A0" | b"B2A1" | b"B2A2" | b"D2B0" | b"D2B1" | b"D2B2" | b"D2B3" | b"B2D0" | b"B2D1" | b"B2D2" | b"B2D3") {
                return Err(unsup_xform());
            }
            tags.push((sig, start, end));
        }
        let [r, g, b] = [*b"rXYZ", *b"gXYZ", *b"bXYZ"].map(|s| parse_xyz(tag_data(bytes, &tags, s)?));
        let (r, g, b) = (r?, g?, b?);
        let to_xyz = std::array::from_fn(|row| [r[row], g[row], b[row]]);
        let from_xyz = inverse(to_xyz)?;
        let _ = parse_xyz(tag_data(bytes, &tags, *b"wtpt")?)?;
        let curves = [
            parse_curve(tag_data(bytes, &tags, *b"rTRC")?)?,
            parse_curve(tag_data(bytes, &tags, *b"gTRC")?)?,
            parse_curve(tag_data(bytes, &tags, *b"bTRC")?)?,
        ];
        Ok(Self { version_major, to_xyz, from_xyz, curves })
    }

    pub const fn version_major(&self) -> u8 { self.version_major }

    pub fn to_pcs_xyz(&self, enc: [f64; 3]) -> Result<[f64; 3], IccError> {
        if enc.iter().any(|v| !v.is_finite() || !(0.0..=1.0).contains(v)) { return Err(err(ErrorKind::Style, "icc: invalid color")); }
        Ok(mul(self.to_xyz, std::array::from_fn(|i| self.curves[i].decode(enc[i]))))
    }

    pub fn from_pcs_xyz(&self, xyz: [f64; 3]) -> Result<IccConversion, IccError> {
        if xyz.iter().any(|v| !v.is_finite()) { return Err(err(ErrorKind::Style, "icc: invalid color")); }
        let lin = mul(self.from_xyz, xyz);
        if lin.iter().any(|v| !v.is_finite()) { return Err(err(ErrorKind::Style, "icc: invalid color")); }
        let rng: [(f64, f64); 3] = std::array::from_fn(|i| (self.curves[i].decode(0.0), self.curves[i].decode(1.0)));
        let gamut_clipped = lin.iter().zip(rng).any(|(&v, (lo, hi))| v < lo - 1e-9 || v > hi + 1e-9);
        let channels = std::array::from_fn(|i| self.curves[i].encode(lin[i].clamp(rng[i].0, rng[i].1)));
        Ok(IccConversion { channels, gamut_clipped })
    }

    pub fn convert_to(&self, dst: &Self, enc: [f64; 3]) -> Result<IccConversion, IccError> { dst.from_pcs_xyz(self.to_pcs_xyz(enc)?) }
    pub fn from_color(&self, color: ProfiledColor) -> Result<IccConversion, IccError> { self.from_pcs_xyz(color.to_xyz_d50()) }

    pub fn to_color(&self, enc: [f64; 3], alpha: f64, dst: RgbProfile) -> Result<ColorConversion, IccError> {
        ProfiledColor::from_xyz_d50(self.to_pcs_xyz(enc)?, alpha, dst).map_err(|_| err(ErrorKind::Style, "icc: invalid color"))
    }
}

fn tag_data<'a>(bytes: &'a [u8], tags: &[([u8; 4], usize, usize)], sig: [u8; 4]) -> Result<&'a [u8], IccError> {
    tags.iter().find(|t| t.0 == sig).map(|&(_, s, e)| &bytes[s..e])
        .ok_or_else(|| ToolkitError::message(ErrorDomain::Widget, ErrorKind::NotFound, format!("icc: missing tag: {sig:?}")))
}

fn sig_at(b: &[u8], off: usize) -> Result<[u8; 4], IccError> {
    b.get(off..off.checked_add(4).ok_or_else(malformed)?).ok_or_else(malformed)?.try_into().map_err(|_| malformed())
}
fn u32_at(b: &[u8], off: usize) -> Result<u32, IccError> { Ok(u32::from_be_bytes(sig_at(b, off)?)) }
fn fixed_at(b: &[u8], off: usize) -> Result<f64, IccError> { Ok(f64::from(i32::from_be_bytes(sig_at(b, off)?)) / 65536.0) }

fn parse_xyz(b: &[u8]) -> Result<[f64; 3], IccError> {
    if b.len() != 20 || b.get(..4) != Some(b"XYZ ") || b[4..8] != [0; 4] { return Err(malformed()); }
    Ok([fixed_at(b, 8)?, fixed_at(b, 12)?, fixed_at(b, 16)?])
}

fn parse_curve(b: &[u8]) -> Result<Curve, IccError> {
    if b.len() < 12 || b[4..8] != [0; 4] { return Err(malformed()); }
    if b.get(..4) == Some(b"para") {
        if b[10..12] != [0; 2] { return Err(malformed()); }
        let kind = usize::from(u16::from_be_bytes([b[8], b[9]]));
        let cnt = *PARA_COUNTS.get(kind).ok_or_else(unsup_xform)?;
        if b.len() != 12 + cnt * 4 { return Err(malformed()); }
        let mut params = [0.0; 7];
        for (i, p) in params[..cnt].iter_mut().enumerate() { *p = fixed_at(b, 12 + i * 4)?; }
        valid_gamma(params[0])?;
        if kind == 0 { return Ok(Curve::Gamma(params[0])); }
        validate_parametric(kind, params)?;
        return Ok(Curve::Parametric { kind, params });
    }
    if b.get(..4) != Some(b"curv") { return Err(unsup_xform()); }
    let cnt = u32_at(b, 8)? as usize;
    if cnt > MAX_ICC_CURVE_SAMPLES || b.len() != 12 + cnt * 2 { return Err(inv_curve()); }
    let sample = |i: usize| u16::from_be_bytes([b[12 + i * 2], b[13 + i * 2]]);
    match cnt {
        0 => Ok(Curve::Linear),
        1 => valid_gamma(f64::from(sample(0)) / 256.0).map(Curve::Gamma),
        _ => {
            let s: Vec<f64> = (0..cnt).map(|i| f64::from(sample(i)) / 65535.0).collect();
            if s[0] != 0.0 || s[cnt - 1] != 1.0 || s.windows(2).any(|w| w[1] < w[0]) { return Err(inv_curve()); }
            Ok(Curve::Sampled(s))
        }
    }
}

fn valid_gamma(g: f64) -> Result<f64, IccError> { if g > 0.0 && g <= 16.0 { Ok(g) } else { Err(inv_curve()) } }

fn parametric_value(kind: usize, [g, a, b, c, d, e, f]: [f64; 7], v: f64) -> f64 {
    match kind {
        1 => if v >= -b / a { (a * v + b).max(0.0).powf(g) } else { 0.0 },
        2 => if v >= -b / a { (a * v + b).max(0.0).powf(g) + c } else { c },
        3 => if v >= d { (a * v + b).max(0.0).powf(g) } else { c * v },
        4 => if v >= d { (a * v + b).max(0.0).powf(g) + e } else { c * v + f },
        _ => v.powf(g),
    }
}

fn validate_parametric(kind: usize, p: [f64; 7]) -> Result<(), IccError> {
    if !(1..=4).contains(&kind) { return Err(unsup_xform()); }
    valid_gamma(p[0])?;
    let [g, a, b, c, d, e, f] = p;
    if a <= 0.0 || (kind >= 3 && (c < 0.0 || !(0.0..=1.0).contains(&d))) { return Err(inv_curve()); }
    let thresh = if kind <= 2 { -b / a } else { d };
    if thresh <= 1.0 && a * thresh.max(0.0) + b < -1e-9 { return Err(inv_curve()); }
    if kind >= 3 {
        let left = c * d + if kind == 4 { f } else { 0.0 };
        let right = (a * d + b).max(0.0).powf(g) + if kind == 4 { e } else { 0.0 };
        if !right.is_finite() || right < left { return Err(inv_curve()); }
    }
    let (lo, hi) = (parametric_value(kind, p, 0.0), parametric_value(kind, p, 1.0));
    if !lo.is_finite() || !hi.is_finite() || lo > hi || lo.abs() > 0.001 || (hi - 1.0).abs() > 0.001 { return Err(inv_curve()); }
    Ok(())
}

fn mul(m: Matrix, v: [f64; 3]) -> [f64; 3] { m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2]) }

fn inverse([[a, b, c], [d, e, f], [g, h, i]]: Matrix) -> Result<Matrix, IccError> {
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if !det.is_finite() || det.abs() <= 1e-12 { return Err(err(ErrorKind::InvalidArgument, "icc: singular matrix")); }
    let res = [
        [e * i - f * h, c * h - b * i, b * f - c * e],
        [f * g - d * i, a * i - c * g, c * d - a * f],
        [d * h - e * g, b * g - a * h, a * e - b * d],
    ].map(|r| r.map(|v| v / det));
    if res.iter().flatten().any(|v| !v.is_finite()) { return Err(err(ErrorKind::InvalidArgument, "icc: singular matrix")); }
    Ok(res)
}
