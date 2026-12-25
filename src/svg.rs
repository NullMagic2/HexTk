//! Parse and rasterize freedesktop icon-theme SVG documents, including GTK symbolic
//! recoloring, into straight sRGB RGBA8 image pixels.

use crate::color::{GdkRgba, ProfiledColor, RgbProfile};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelDimensions;
use crate::image::ImagePixels;
use crate::surface::{CpuSurface, MAX_COLOR_CHANNEL, MAX_SURFACE_PIXELS, RgbaPixel};
use crate::vector_cpu::render_vector_cpu;
use crate::vector_path::{
    FlattenOptions, FlattenedPath, MIN_PATH_FLATTEN_TOLERANCE, PathBounds, PathCommand,
    PathFillRule, PathPoint, PathSnapshot,
};
use crate::vector_render::{
    MAX_VECTOR_FILL_JOBS, MAX_VECTOR_GPU_EDGES, MAX_VECTOR_GRADIENT_STOPS,
    MAX_VECTOR_SCENE_GRADIENT_STOPS, VectorCoverage, VectorGradientInterpolation,
    VectorGradientSpread, VectorGradientStop, VectorLinearGradient, VectorPaint, VectorPaintFill,
    VectorRadialGradient, VectorScene,
};
use crate::vector_stroke::{
    MAX_STROKE_LENGTH, MIN_STROKE_ARC_TOLERANCE, MIN_STROKE_LENGTH, StrokeCap, StrokeDash,
    StrokeGeometry, StrokeJoin, StrokeOptions,
};
use crate::vector_transform::VectorTransform;
use crate::xml::{MAX_XML_BYTES, Xml};
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::sync::Arc;

pub(crate) const MAX_SVG_BYTES: usize = MAX_XML_BYTES;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const LATIN1_ENCODINGS: [&str; 4] = ["iso-8859-1", "iso8859-1", "latin1", "latin-1"];
const SNIFF_BYTES: usize = 4096;
const MAX_ENTITY_DEFS: usize = 256;
const MAX_ENTITY_VAL_BYTES: usize = 65_536;
const MAX_ENTITY_NAME_BYTES: usize = 64;
const MAX_STYLE_RULES: usize = 1024;
const MAX_SELECTOR_COMPOUNDS: usize = 4;
const MAX_HREF_CHAIN: usize = 16;
const MAX_USE_DEPTH: usize = 32;
const MAX_RENDER_DEPTH: usize = 256;
const MAX_VISITED_ELEMENTS: usize = 1 << 20;
const MAX_PAINT_OPS: usize = 65_536;
const MAX_LAYER_DEPTH: usize = 16;
const MAX_LAYER_PIXELS: u64 = 1 << 25;
const MAX_DASH_SEGMENTS: f64 = 16_384.0;
const MAX_TOLERANCE_RETRIES: usize = 6;
const DEVICE_FLATTEN_TOL: f64 = 0.1;
const MIN_VISIBLE_ALPHA: f64 = 1.0 / 1024.0;
const MIN_STOP_GAP: f64 = 1.0e-6;
const CH_MAX: f64 = MAX_COLOR_CHANNEL as f64;
const CH_MAX_F32: f32 = MAX_COLOR_CHANNEL as f32;
const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];
const TRANSPARENT: [f64; 4] = [0.0; 4];

pub type SvgError = ToolkitError;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SvgSymbolicPalette {
    pub foreground: [f64; 4],
    pub success: [f64; 4],
    pub warning: [f64; 4],
    pub error: [f64; 4],
}

#[derive(Clone, Debug)]
pub struct SvgDocument {
    data: Arc<DocumentData>,
}

fn svg_err(kind: ErrorKind, msg: &'static str) -> SvgError {
    ToolkitError::new(ErrorDomain::Widget, kind, msg)
}
fn overflow_err(msg: &'static str) -> SvgError {
    ToolkitError::new(ErrorDomain::Render, ErrorKind::Overflow, msg)
}
fn invalid_size_err() -> SvgError {
    svg_err(ErrorKind::InvalidGeometry, "svg: invalid render size")
}

pub fn is_svg(input: &[u8]) -> bool {
    let text = sniff_text(&input[..input.len().min(SNIFF_BYTES)]);
    match skip_prolog(&text) {
        Some(rest) => root_name_is_svg(rest),
        None => text.contains("<svg"),
    }
}

impl SvgDocument {
    pub fn parse(input: &[u8]) -> Result<Self, SvgError> {
        let text = decode_input(input)?;
        let markup = prepare_markup(&text)?;
        let xml = Xml::parse_namespaced(&markup)?;
        let mut builder = TreeBuilder { xml: &xml, elements: Vec::new(), styles: Vec::new() };
        let root = builder.build(xml.root, None, &NamespaceScope::default());
        let TreeBuilder { mut elements, styles, .. } = builder;
        if elements[root].kind != ElementKind::Svg {
            return Err(svg_err(ErrorKind::InvalidArgument, "svg: not svg"));
        }
        let mut ids = HashMap::new();
        for (i, el) in elements.iter().enumerate() {
            if let Some(id) = el.attributes.get("id") {
                ids.entry(id.clone()).or_insert(i);
            }
        }
        let mut rules = Vec::new();
        for style in &styles {
            parse_stylesheet(style, &ids, &mut rules);
        }
        apply_cascade(&mut elements, &rules, &ids);
        let view_box = elements[root].attributes.get("viewBox").and_then(|s| parse_view_box(s));
        let aspect = parse_aspect_ratio(elements[root].attributes.get("preserveAspectRatio"));
        let size = intrinsic_size(&elements[root], view_box)?;
        Ok(Self { data: Arc::new(DocumentData { elements, ids, root, size, view_box, aspect }) })
    }

    pub fn intrinsic_size(&self) -> (f64, f64) { self.data.size }

    pub fn render(
        &self,
        width: u32,
        height: u32,
        palette: Option<&SvgSymbolicPalette>,
    ) -> Result<ImagePixels, SvgError> {
        let dims = PixelDimensions::new(width, height).map_err(|_| invalid_size_err())?;
        if dims.pixel_count() > MAX_SURFACE_PIXELS { return Err(invalid_size_err()); }
        let data = &*self.data;
        let mut renderer = Renderer::new(data, palette, dims)?;
        let (iw, ih) = data.size;
        let device = Matrix::scaling(f64::from(width) / iw, f64::from(height) / ih);
        let (view, viewport) = match data.view_box {
            Some(vb) => (viewport_transform(vb, data.aspect, 0.0, 0.0, iw, ih), Viewport { w: vb.w, h: vb.h }),
            None => (Matrix::IDENTITY, Viewport { w: iw, h: ih }),
        };
        let root = &data.elements[data.root];
        let style = renderer.element_style(data.root, &Style::initial());
        if style.display {
            let ctm = device.mul(root.transform).mul(view);
            renderer.render_group(&style, ctm, viewport, &root.children)?;
        }
        renderer.finish()
    }
}

#[derive(Debug)]
struct DocumentData {
    elements: Vec<Element>,
    ids: HashMap<String, usize>,
    root: usize,
    size: (f64, f64),
    view_box: Option<ViewBox>,
    aspect: AspectRatio,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ElementKind {
    Svg, Group, Symbol, Use, Switch, Path, Rect, Circle, Ellipse, Line, Polyline, Polygon,
    LinearGradient, RadialGradient, Stop, Style, Other,
}

impl ElementKind {
    fn from_local_name(name: &str) -> Self {
        match name {
            "svg" => Self::Svg,
            "g" | "a" => Self::Group,
            "symbol" => Self::Symbol,
            "use" => Self::Use,
            "switch" => Self::Switch,
            "path" => Self::Path,
            "rect" => Self::Rect,
            "circle" => Self::Circle,
            "ellipse" => Self::Ellipse,
            "line" => Self::Line,
            "polyline" => Self::Polyline,
            "polygon" => Self::Polygon,
            "linearGradient" => Self::LinearGradient,
            "radialGradient" => Self::RadialGradient,
            "stop" => Self::Stop,
            "style" => Self::Style,
            _ => Self::Other,
        }
    }
    fn is_shape(self) -> bool {
        matches!(self, Self::Path | Self::Rect | Self::Circle | Self::Ellipse | Self::Line | Self::Polyline | Self::Polygon)
    }
    fn is_graphic(self) -> bool {
        self.is_shape() || matches!(self, Self::Svg | Self::Group | Self::Use | Self::Switch)
    }
    fn is_gradient(self) -> bool { matches!(self, Self::LinearGradient | Self::RadialGradient) }
}

#[derive(Debug)]
struct Element {
    kind: ElementKind,
    name: String,
    attributes: BTreeMap<String, String>,
    parent: Option<usize>,
    children: Vec<usize>,
    classes: Vec<String>,
    transform: Matrix,
    specified: Vec<(Property, Value)>,
    fill_key: Option<CascadeKey>,
}

#[derive(Clone, Debug)]
struct NamespaceScope {
    default_svg: bool,
    bindings: Vec<(String, String)>,
}

impl Default for NamespaceScope {
    fn default() -> Self { Self { default_svg: true, bindings: Vec::new() } }
}

impl NamespaceScope {
    fn nested(&self, attrs: &BTreeMap<String, String>) -> Self {
        let mut scope = self.clone();
        for (name, val) in attrs {
            if name == "xmlns" {
                scope.default_svg = val == SVG_NS;
            } else if let Some(("xmlns", prefix)) = name.split_once(':') {
                scope.bindings.push((prefix.to_owned(), val.clone()));
            }
        }
        scope
    }
    fn uri(&self, prefix: &str) -> Option<&str> {
        self.bindings.iter().rev().find(|(b, _)| b == prefix).map(|(_, u)| u.as_str())
    }
}

struct TreeBuilder<'x> {
    xml: &'x Xml,
    elements: Vec<Element>,
    styles: Vec<String>,
}

impl TreeBuilder<'_> {
    fn build(&mut self, node: usize, parent: Option<usize>, scope: &NamespaceScope) -> usize {
        let source = &self.xml.nodes[node];
        let scope = scope.nested(&source.attributes);
        let (in_svg, local) = match source.name.split_once(':') {
            Some((prefix, local)) => (scope.uri(prefix) == Some(SVG_NS), local),
            None => (scope.default_svg, source.name.as_str()),
        };
        let kind = if in_svg { ElementKind::from_local_name(local) } else { ElementKind::Other };
        let name = if in_svg { local.to_owned() } else { source.name.clone() };
        let attributes: BTreeMap<String, String> = source
            .attributes
            .iter()
            .filter_map(|(k, v)| match k.split_once(':') {
                None => (k != "xmlns").then(|| (k.clone(), v.clone())),
                Some((p, l)) => (p != "xmlns" && (p == "xlink" || scope.uri(p) == Some(XLINK_NS)))
                    .then(|| (format!("xlink:{l}"), v.clone())),
            })
            .collect();
        let classes = attributes
            .get("class")
            .map(|t| t.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default();
        let transform = attributes.get("transform").and_then(|t| parse_transform(t)).unwrap_or(Matrix::IDENTITY);
        if kind == ElementKind::Style
            && attributes.get("type").is_none_or(|m| m.trim().is_empty() || m.trim().eq_ignore_ascii_case("text/css"))
        {
            self.styles.push(source.text.clone());
        }
        let index = self.elements.len();
        self.elements.push(Element {
            kind, name, attributes, parent, children: Vec::new(), classes, transform,
            specified: Vec::new(), fill_key: None,
        });
        for &child in &source.children {
            let built = self.build(child, Some(index), &scope);
            self.elements[index].children.push(built);
        }
        index
    }
}

impl DocumentData {
    fn reference(&self, el: &Element) -> Option<usize> {
        let target = el.attributes.get("href").or_else(|| el.attributes.get("xlink:href"))?;
        self.ids.get(target.trim().strip_prefix('#')?).copied()
    }

    fn is_ancestor(&self, candidate: usize, index: usize) -> bool {
        let mut cur = Some(index);
        while let Some(el) = cur {
            if el == candidate { return true; }
            cur = self.elements[el].parent;
        }
        false
    }

    fn document_style(&self, index: usize) -> Style {
        let mut lineage = vec![index];
        let mut cur = index;
        while let Some(parent) = self.elements[cur].parent {
            lineage.push(parent);
            cur = parent;
        }
        let mut style = Style::initial();
        for &el in lineage.iter().rev() {
            style = Style::derive(&style, &self.elements[el].specified);
        }
        style
    }

    fn gradient_chain(&self, index: usize) -> Vec<usize> {
        let mut chain = vec![index];
        let mut cur = index;
        while chain.len() < MAX_HREF_CHAIN {
            let Some(next) = self.reference(&self.elements[cur]) else { break };
            if chain.contains(&next) || !self.elements[next].kind.is_gradient() { break; }
            chain.push(next);
            cur = next;
        }
        chain
    }

    fn chain_attr(&self, chain: &[usize], name: &str, kind: Option<ElementKind>) -> Option<&str> {
        chain.iter().map(|&i| &self.elements[i])
            .filter(|e| kind.is_none_or(|k| e.kind == k))
            .find_map(|e| e.attributes.get(name).map(String::as_str))
    }

    fn gradient_stops(&self, chain: &[usize], opacity: f64) -> Vec<(f64, [f64; 4])> {
        let is_stop = |c: usize| self.elements[c].kind == ElementKind::Stop;
        let Some(&owner) = chain.iter().find(|&&i| self.elements[i].children.iter().any(|&c| is_stop(c))) else {
            return Vec::new();
        };
        let mut stops = Vec::new();
        let mut prev = 0.0;
        for &child in self.elements[owner].children.iter().filter(|&&c| is_stop(c)) {
            if stops.len() + 2 >= MAX_VECTOR_GRADIENT_STOPS { break; }
            let offset = self.elements[child].attributes.get("offset")
                .and_then(|t| parse_fraction(t)).unwrap_or(0.0).clamp(0.0, 1.0).max(prev);
            prev = offset;
            let st = self.document_style(child);
            let [r, g, b, a] = match st.stop_color { ColorValue::Current => st.color, ColorValue::Rgba(c) => c };
            stops.push((offset, [r, g, b, a * st.stop_opacity * opacity]));
        }
        stops
    }

    fn resolve_paint(&self, paint: Paint, ctx: &PaintContext) -> Option<PreparedPaint> {
        match paint {
            Paint::Disabled => None,
            Paint::Color(c) => solid_paint(c, ctx.opacity),
            Paint::CurrentColor => solid_paint(ctx.current_color, ctx.opacity),
            Paint::Server { element, fallback } => {
                if let Some(i) = element {
                    if self.elements[i].kind.is_gradient() { return self.gradient_paint(i, ctx); }
                }
                match fallback {
                    PaintFallback::Missing | PaintFallback::Disabled => None,
                    PaintFallback::Color(c) => solid_paint(c, ctx.opacity),
                    PaintFallback::CurrentColor => solid_paint(ctx.current_color, ctx.opacity),
                }
            }
        }
    }

    fn gradient_paint(&self, index: usize, ctx: &PaintContext) -> Option<PreparedPaint> {
        let chain = self.gradient_chain(index);
        let stops = self.gradient_stops(&chain, ctx.opacity);
        let last = stops.last()?.1;
        if stops.len() == 1 { return solid_paint(last, 1.0); }
        let kind = self.elements[index].kind;
        let user_space = self.chain_attr(&chain, "gradientUnits", None).is_some_and(|u| u.trim() == "userSpaceOnUse");
        let spread = match self.chain_attr(&chain, "spreadMethod", None).map(str::trim) {
            Some("reflect") => VectorGradientSpread::Reflect,
            Some("repeat") => VectorGradientSpread::Repeat,
            _ => VectorGradientSpread::Pad,
        };
        let g_tf = self.chain_attr(&chain, "gradientTransform", None).and_then(parse_transform).unwrap_or(Matrix::IDENTITY);
        let units = if user_space {
            Matrix::IDENTITY
        } else {
            let b = ctx.bounds?;
            let (w, h) = (b.maximum().x() - b.minimum().x(), b.maximum().y() - b.minimum().y());
            if w <= 0.0 || h <= 0.0 { return None; }
            Matrix::new(w, 0.0, 0.0, h, b.minimum().x(), b.minimum().y())
        };
        let tf = ctx.ctm.mul(units).mul(g_tf).vector();
        let coord = |name: &str, default: Length, axis: Axis| {
            let len = self.chain_attr(&chain, name, Some(kind)).and_then(parse_length).unwrap_or(default);
            match (user_space, len) {
                (true, l) => l.resolve(axis, ctx.viewport),
                (false, Length::Absolute(v) | Length::Relative(v)) => v,
            }
        };
        let vstops = vector_stops(&stops);
        let paint = match (kind, tf, vstops) {
            (ElementKind::LinearGradient, Some(tf), Some(stops)) => {
                let s = [coord("x1", Length::Relative(0.0), Axis::H), coord("y1", Length::Relative(0.0), Axis::V)];
                let e = [coord("x2", Length::Relative(1.0), Axis::H), coord("y2", Length::Relative(0.0), Axis::V)];
                linear_gradient(s, e, spread, stops, tf)
            }
            (ElementKind::RadialGradient, Some(tf), Some(stops)) => {
                let c = [coord("cx", Length::Relative(0.5), Axis::H), coord("cy", Length::Relative(0.5), Axis::V)];
                let r = coord("r", Length::Relative(0.5), Axis::D);
                let f = [coord("fx", Length::Absolute(c[0]), Axis::H), coord("fy", Length::Absolute(c[1]), Axis::V)];
                let fr = coord("fr", Length::Absolute(0.0), Axis::D);
                radial_gradient(c, r, f, fr, spread, stops, tf)
            }
            _ => None,
        };
        match paint {
            Some((paint, stops)) => Some(PreparedPaint { paint, fallback: profiled_color(last)?, stops }),
            None => solid_paint(last, 1.0),
        }
    }
}

fn linear_gradient(
    s: [f64; 2], e: [f64; 2], spread: VectorGradientSpread,
    stops: Vec<VectorGradientStop>, tf: VectorTransform,
) -> Option<(VectorPaint, usize)> {
    if s == e { return None; }
    let count = stops.len();
    let g = VectorLinearGradient::new(PathPoint::new(s[0], s[1]).ok()?, PathPoint::new(e[0], e[1]).ok()?, spread, stops)
        .ok()?.with_interpolation(VectorGradientInterpolation::EncodedSrgb).ok()?.transformed(tf).ok()?;
    Some((VectorPaint::LinearGradient(g), count))
}

fn radial_gradient(
    c: [f64; 2], r: f64, f: [f64; 2], fr: f64, spread: VectorGradientSpread,
    stops: Vec<VectorGradientStop>, tf: VectorTransform,
) -> Option<(VectorPaint, usize)> {
    if !(r > 0.0 && fr >= 0.0) { return None; }
    let off = [f[0] - c[0], f[1] - c[1]];
    let dist = off[0].hypot(off[1]);
    let f = if dist > r { let s = r / dist; [c[0] + off[0] * s, c[1] + off[1] * s] } else { f };
    let count = stops.len();
    let cp = PathPoint::new(c[0], c[1]).ok()?;
    let g = if f == c && fr == 0.0 {
        VectorRadialGradient::new(cp, r, spread, stops)
    } else {
        VectorRadialGradient::new_two_circle(PathPoint::new(f[0], f[1]).ok()?, fr, cp, r, spread, stops)
    }
    .ok()?.with_interpolation(VectorGradientInterpolation::EncodedSrgb).ok()?.transformed(tf).ok()?;
    Some((VectorPaint::RadialGradient(g), count))
}

fn vector_stops(stops: &[(f64, [f64; 4])]) -> Option<Vec<VectorGradientStop>> {
    let mut out: Vec<VectorGradientStop> = Vec::with_capacity(stops.len() + 2);
    for &(off, color) in stops {
        let offset = match out.last() {
            Some(p) if off - p.offset < MIN_STOP_GAP => p.offset,
            _ => off,
        };
        out.push(VectorGradientStop { offset, color: profiled_color(color)? });
    }
    let first = *out.first()?;
    if first.offset < MIN_STOP_GAP { out[0].offset = 0.0; } else { out.insert(0, VectorGradientStop { offset: 0.0, ..first }); }
    let last = *out.last()?;
    let last_i = out.len() - 1;
    if 1.0 - last.offset < MIN_STOP_GAP {
        out[last_i].offset = 1.0;
        for s in &mut out { s.offset = s.offset.min(1.0); }
    } else {
        out.push(VectorGradientStop { offset: 1.0, ..last });
    }
    (out.len() <= MAX_VECTOR_GRADIENT_STOPS).then_some(out)
}

fn profiled_color(color: [f64; 4]) -> Option<ProfiledColor> {
    let fin = |v: f64| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let [r, g, b, a] = color;
    let a = fin(a);
    let a = if a < MIN_VISIBLE_ALPHA { 0.0 } else { a };
    ProfiledColor::new([fin(r), fin(g), fin(b)], a, RgbProfile::Srgb).ok()
}

fn solid_paint(color: [f64; 4], opacity: f64) -> Option<PreparedPaint> {
    let [r, g, b, a] = color;
    let a = a * opacity;
    if !(a >= MIN_VISIBLE_ALPHA) { return None; }
    let c = profiled_color([r, g, b, a])?;
    Some(PreparedPaint { paint: VectorPaint::Solid(c), fallback: c, stops: 0 })
}

#[derive(Debug)]
struct PreparedPaint { paint: VectorPaint, fallback: ProfiledColor, stops: usize }

struct PaintContext {
    current_color: [f64; 4],
    opacity: f64,
    bounds: Option<PathBounds>,
    ctm: Matrix,
    viewport: Viewport,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum PaintFallback { Missing, Disabled, Color([f64; 4]), CurrentColor }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Paint { Disabled, Color([f64; 4]), CurrentColor, Server { element: Option<usize>, fallback: PaintFallback } }

#[derive(Clone, Copy, Debug, PartialEq)]
enum ColorValue { Current, Rgba([f64; 4]) }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Length { Absolute(f64), Relative(f64) }

#[derive(Clone, Copy, Debug)]
enum Axis { H, V, D }

#[derive(Clone, Copy, Debug)]
struct Viewport { w: f64, h: f64 }

impl Length {
    fn resolve(self, axis: Axis, vp: Viewport) -> f64 {
        match self {
            Self::Absolute(v) => v,
            Self::Relative(f) => f * match axis {
                Axis::H => vp.w,
                Axis::V => vp.h,
                Axis::D => ((vp.w * vp.w + vp.h * vp.h) * 0.5).sqrt(),
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Property {
    Fill, FillOpacity, FillRule, Stroke, StrokeWidth, StrokeOpacity, StrokeLinecap,
    StrokeLinejoin, StrokeMiterlimit, StrokeDasharray, StrokeDashoffset, Opacity,
    Color, Display, Visibility, StopColor, StopOpacity,
}

impl Property {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "fill" => Self::Fill,
            "fill-opacity" => Self::FillOpacity,
            "fill-rule" => Self::FillRule,
            "stroke" => Self::Stroke,
            "stroke-width" => Self::StrokeWidth,
            "stroke-opacity" => Self::StrokeOpacity,
            "stroke-linecap" => Self::StrokeLinecap,
            "stroke-linejoin" => Self::StrokeLinejoin,
            "stroke-miterlimit" => Self::StrokeMiterlimit,
            "stroke-dasharray" => Self::StrokeDasharray,
            "stroke-dashoffset" => Self::StrokeDashoffset,
            "opacity" => Self::Opacity,
            "color" => Self::Color,
            "display" => Self::Display,
            "visibility" => Self::Visibility,
            "stop-color" => Self::StopColor,
            "stop-opacity" => Self::StopOpacity,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Value {
    Inherit, Paint(Paint), Number(f64), Length(Length), Rule(PathFillRule),
    Cap(StrokeCap), Join(StrokeJoin), Dashes(Option<Arc<[Length]>>), Color(ColorValue), Flag(bool),
}

fn parse_value(prop: Property, text: &str, ids: &HashMap<String, usize>) -> Option<Value> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("inherit") { return Some(Value::Inherit); }
    let kw = text.to_ascii_lowercase();
    match prop {
        Property::Fill | Property::Stroke => parse_paint(text, ids).map(Value::Paint),
        Property::FillOpacity | Property::StrokeOpacity | Property::Opacity | Property::StopOpacity => {
            parse_fraction(text).map(|v| Value::Number(v.clamp(0.0, 1.0)))
        }
        Property::FillRule => match kw.as_str() {
            "nonzero" => Some(Value::Rule(PathFillRule::NonZero)),
            "evenodd" => Some(Value::Rule(PathFillRule::EvenOdd)),
            _ => None,
        },
        Property::StrokeWidth => parse_length(text)
            .filter(|l| !matches!(l, Length::Absolute(v) | Length::Relative(v) if *v < 0.0))
            .map(Value::Length),
        Property::StrokeDashoffset => parse_length(text).map(Value::Length),
        Property::StrokeLinecap => match kw.as_str() {
            "butt" => Some(Value::Cap(StrokeCap::Butt)),
            "round" => Some(Value::Cap(StrokeCap::Round)),
            "square" => Some(Value::Cap(StrokeCap::Square)),
            _ => None,
        },
        Property::StrokeLinejoin => match kw.as_str() {
            "miter" | "miter-clip" | "arcs" => Some(Value::Join(StrokeJoin::Miter)),
            "round" => Some(Value::Join(StrokeJoin::Round)),
            "bevel" => Some(Value::Join(StrokeJoin::Bevel)),
            _ => None,
        },
        Property::StrokeMiterlimit => parse_number(text).filter(|v| *v >= 1.0).map(Value::Number),
        Property::StrokeDasharray => parse_dash_array(text).map(Value::Dashes),
        Property::Color | Property::StopColor => {
            if kw == "currentcolor" { Some(Value::Color(ColorValue::Current)) }
            else { parse_color(text).map(|c| Value::Color(ColorValue::Rgba(c))) }
        }
        Property::Display => {
            if kw == "none" { Some(Value::Flag(false)) }
            else { (!text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then_some(Value::Flag(true)) }
        }
        Property::Visibility => match kw.as_str() {
            "visible" => Some(Value::Flag(true)),
            "hidden" | "collapse" => Some(Value::Flag(false)),
            _ => None,
        },
    }
}

fn parse_dash_array(text: &str) -> Option<Option<Arc<[Length]>>> {
    if text.eq_ignore_ascii_case("none") { return Some(None); }
    let lens = text.split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|t| !t.is_empty()).map(parse_length).collect::<Option<Vec<_>>>()?;
    if lens.is_empty() || lens.iter().any(|l| matches!(l, Length::Absolute(v) | Length::Relative(v) if *v < 0.0)) {
        return None;
    }
    Some(Some(lens.into()))
}

fn parse_paint(text: &str, ids: &HashMap<String, usize>) -> Option<Paint> {
    let kw = text.to_ascii_lowercase();
    match kw.as_str() {
        "none" | "context-fill" | "context-stroke" => return Some(Paint::Disabled),
        "currentcolor" => return Some(Paint::CurrentColor),
        _ => {}
    }
    if !kw.starts_with("url(") { return parse_color(text).map(Paint::Color); }
    let close = text.find(')')?;
    let r = text[4..close].trim().trim_matches(|c| c == '"' || c == '\'');
    let element = r.strip_prefix('#').and_then(|id| ids.get(id).copied());
    let rest = text[close + 1..].trim();
    let fallback = match rest.to_ascii_lowercase().as_str() {
        "" => PaintFallback::Missing,
        "none" => PaintFallback::Disabled,
        "currentcolor" => PaintFallback::CurrentColor,
        _ => PaintFallback::Color(parse_color(rest)?),
    };
    Some(Paint::Server { element, fallback })
}

fn parse_color(text: &str) -> Option<[f64; 4]> {
    let text = text.trim();
    let text = text.find("icc-color(").map_or(text, |p| text[..p].trim());
    if text.eq_ignore_ascii_case("transparent") { return Some(TRANSPARENT); }
    if let Some(hex) = text.strip_prefix('#') { return parse_hex_color(hex); }
    if let Some(open) = text.find('(') {
        let name = text[..open].trim().to_ascii_lowercase();
        let body = text[open + 1..].strip_suffix(')')?;
        return matches!(name.as_str(), "rgb" | "rgba").then(|| parse_rgb_function(body)).flatten();
    }
    if !text.bytes().all(|b| b.is_ascii_alphanumeric()) { return None; }
    let c = GdkRgba::parse(text).ok()?;
    Some([c.red, c.green, c.blue, c.alpha])
}

fn parse_hex_color(hex: &str) -> Option<[f64; 4]> {
    let d = hex.chars().map(|c| c.to_digit(16).map(f64::from)).collect::<Option<Vec<_>>>()?;
    let ch: Vec<f64> = match d.len() {
        3 | 4 => d.iter().map(|v| v / 15.0).collect(),
        6 | 8 => d.chunks_exact(2).map(|p| (p[0] * 16.0 + p[1]) / CH_MAX).collect(),
        _ => return None,
    };
    let mut color = BLACK;
    color[..ch.len()].copy_from_slice(&ch);
    Some(color)
}

fn parse_rgb_function(body: &str) -> Option<[f64; 4]> {
    let toks: Vec<&str> = body.split(|c: char| c == ',' || c == '/' || c.is_ascii_whitespace())
        .filter(|t| !t.is_empty()).collect();
    if toks.len() != 3 && toks.len() != 4 { return None; }
    let mut color = BLACK;
    for (i, tok) in toks.iter().enumerate() {
        let v = if i == 3 {
            parse_fraction(tok)?
        } else if let Some(p) = tok.strip_suffix('%') {
            parse_number(p)? / 100.0
        } else {
            parse_number(tok)? / CH_MAX
        };
        color[i] = v.clamp(0.0, 1.0);
    }
    Some(color)
}

fn parse_number(text: &str) -> Option<f64> {
    let t = text.trim();
    let (v, end) = scan_number(t.as_bytes(), 0)?;
    (end == t.len()).then_some(v)
}

fn parse_fraction(text: &str) -> Option<f64> {
    let t = text.trim();
    match t.strip_suffix('%') { Some(p) => parse_number(p).map(|v| v / 100.0), None => parse_number(t) }
}

fn parse_length(text: &str) -> Option<Length> {
    let t = text.trim();
    let (v, end) = scan_number(t.as_bytes(), 0)?;
    let factor = match t[end..].to_ascii_lowercase().as_str() {
        "" | "px" => 1.0,
        "%" => return Some(Length::Relative(v / 100.0)),
        "pt" => 96.0 / 72.0,
        "pc" => 96.0 / 6.0,
        "mm" => 96.0 / 25.4,
        "cm" => 96.0 / 2.54,
        "in" => 96.0,
        "em" => 16.0,
        "ex" => 8.0,
        _ => return None,
    };
    let v = v * factor;
    v.is_finite().then_some(Length::Absolute(v))
}

fn length_attr(el: &Element, name: &str) -> Option<Length> {
    el.attributes.get(name).and_then(|t| parse_length(t))
}

fn scan_number(bytes: &[u8], start: usize) -> Option<(f64, usize)> {
    let digits_from = |mut i: usize| { while bytes.get(i).is_some_and(u8::is_ascii_digit) { i += 1; } i };
    let mut i = start;
    if matches!(bytes.get(i), Some(b'+' | b'-')) { i += 1; }
    let int_end = digits_from(i);
    let mut digits = int_end - i;
    i = int_end;
    if bytes.get(i) == Some(&b'.') {
        let frac_end = digits_from(i + 1);
        if frac_end > i + 1 || digits > 0 { digits += frac_end - i - 1; i = frac_end; }
    }
    if digits == 0 { return None; }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut exp = i + 1;
        if matches!(bytes.get(exp), Some(b'+' | b'-')) { exp += 1; }
        let exp_end = digits_from(exp);
        if exp_end > exp { i = exp_end; }
    }
    let v: f64 = std::str::from_utf8(&bytes[start..i]).ok()?.parse().ok()?;
    v.is_finite().then_some((v, i))
}

struct Scanner<'a> { bytes: &'a [u8], pos: usize }

impl<'a> Scanner<'a> {
    fn new(text: &'a str) -> Self { Self { bytes: text.as_bytes(), pos: 0 } }
    fn peek(&self) -> Option<u8> { self.bytes.get(self.pos).copied() }
    fn at_end(&self) -> bool { self.pos >= self.bytes.len() }
    fn skip_ws(&mut self) { while self.peek().is_some_and(|b| b.is_ascii_whitespace()) { self.pos += 1; } }
    fn skip_sep(&mut self) { self.skip_ws(); if self.peek() == Some(b',') { self.pos += 1; self.skip_ws(); } }
    fn eat(&mut self, b: u8) -> bool { if self.peek() == Some(b) { self.pos += 1; true } else { false } }
    fn number(&mut self) -> Option<f64> {
        self.skip_sep();
        let (v, next) = scan_number(self.bytes, self.pos)?;
        self.pos = next;
        Some(v)
    }
    fn pair(&mut self) -> Option<[f64; 2]> { Some([self.number()?, self.number()?]) }
    fn flag(&mut self) -> Option<bool> {
        self.skip_sep();
        let f = match self.peek()? { b'0' => false, b'1' => true, _ => return None };
        self.pos += 1;
        Some(f)
    }
    fn ident(&mut self) -> &'a str {
        let s = self.pos;
        while self.peek().is_some_and(|b| b.is_ascii_alphabetic()) { self.pos += 1; }
        std::str::from_utf8(&self.bytes[s..self.pos]).unwrap_or_default()
    }
}

fn parse_number_list(text: &str) -> Option<Vec<f64>> {
    let mut sc = Scanner::new(text);
    let mut out = Vec::new();
    loop {
        sc.skip_sep();
        if sc.at_end() { return Some(out); }
        out.push(sc.number()?);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Matrix { xx: f64, yx: f64, xy: f64, yy: f64, dx: f64, dy: f64 }

impl Matrix {
    const IDENTITY: Self = Self::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
    const fn new(xx: f64, yx: f64, xy: f64, yy: f64, dx: f64, dy: f64) -> Self { Self { xx, yx, xy, yy, dx, dy } }
    const fn translation(dx: f64, dy: f64) -> Self { Self::new(1.0, 0.0, 0.0, 1.0, dx, dy) }
    const fn scaling(x: f64, y: f64) -> Self { Self::new(x, 0.0, 0.0, y, 0.0, 0.0) }
    fn rotation(rad: f64) -> Self { let (s, c) = rad.sin_cos(); Self::new(c, s, -s, c, 0.0, 0.0) }
    fn mul(self, o: Self) -> Self {
        Self {
            xx: self.xx * o.xx + self.xy * o.yx, yx: self.yx * o.xx + self.yy * o.yx,
            xy: self.xx * o.xy + self.xy * o.yy, yy: self.yx * o.xy + self.yy * o.yy,
            dx: self.xx * o.dx + self.xy * o.dy + self.dx, dy: self.yx * o.dx + self.yy * o.dy + self.dy,
        }
    }
    fn vector(self) -> Option<VectorTransform> { VectorTransform::new(self.xx, self.xy, self.yx, self.yy, self.dx, self.dy).ok() }
    fn norm(self) -> f64 { (self.xx * self.xx + self.xy * self.xy + self.yx * self.yx + self.yy * self.yy).sqrt() }
    fn is_invertible(self) -> bool { let d = self.xx * self.yy - self.xy * self.yx; d.is_finite() && d != 0.0 }
}

fn parse_transform(text: &str) -> Option<Matrix> {
    let mut sc = Scanner::new(text);
    let mut m = Matrix::IDENTITY;
    loop {
        sc.skip_sep();
        if sc.at_end() { return Some(m); }
        let name = sc.ident();
        sc.skip_ws();
        if !sc.eat(b'(') { return None; }
        let mut args = Vec::new();
        loop {
            sc.skip_sep();
            if sc.eat(b')') { break; }
            if args.len() == 6 { return None; }
            args.push(sc.number()?);
        }
        let step = match (name, args.as_slice()) {
            ("matrix", &[xx, yx, xy, yy, dx, dy]) => Matrix::new(xx, yx, xy, yy, dx, dy),
            ("translate", &[dx]) => Matrix::translation(dx, 0.0),
            ("translate", &[dx, dy]) => Matrix::translation(dx, dy),
            ("scale", &[s]) => Matrix::scaling(s, s),
            ("scale", &[x, y]) => Matrix::scaling(x, y),
            ("rotate", &[a]) => Matrix::rotation(a.to_radians()),
            ("rotate", &[a, x, y]) => Matrix::translation(x, y).mul(Matrix::rotation(a.to_radians())).mul(Matrix::translation(-x, -y)),
            ("skewX", &[a]) => Matrix::new(1.0, 0.0, a.to_radians().tan(), 1.0, 0.0, 0.0),
            ("skewY", &[a]) => Matrix::new(1.0, a.to_radians().tan(), 0.0, 1.0, 0.0, 0.0),
            _ => return None,
        };
        m = m.mul(step);
    }
}

#[derive(Clone, Copy, Debug)]
struct ViewBox { x: f64, y: f64, w: f64, h: f64 }

#[derive(Clone, Copy, Debug)]
struct AspectRatio { align: Option<(f64, f64)>, slice: bool }

fn parse_view_box(text: &str) -> Option<ViewBox> {
    match parse_number_list(text)?.as_slice() {
        &[x, y, w, h] if w > 0.0 && h > 0.0 => Some(ViewBox { x, y, w, h }),
        _ => None,
    }
}

fn parse_aspect_ratio(text: Option<&String>) -> AspectRatio {
    let default = AspectRatio { align: Some((0.5, 0.5)), slice: false };
    let Some(text) = text else { return default };
    let mut toks = text.split_whitespace().peekable();
    if toks.peek() == Some(&"defer") { toks.next(); }
    let frac = |s: &str| match s { "Min" => Some(0.0), "Mid" => Some(0.5), "Max" => Some(1.0), _ => None };
    let align = match toks.next() {
        Some("none") => None,
        Some(t) => match t.strip_prefix('x').and_then(|r| r.split_once('Y')).and_then(|(x, y)| Some((frac(x)?, frac(y)?))) {
            Some(a) => Some(a),
            None => return default,
        },
        None => return default,
    };
    let slice = match toks.next() { None | Some("meet") => false, Some("slice") => true, Some(_) => return default };
    AspectRatio { align, slice }
}

fn viewport_transform(vb: ViewBox, aspect: AspectRatio, x: f64, y: f64, w: f64, h: f64) -> Matrix {
    let (sx, sy) = (w / vb.w, h / vb.h);
    let Some((ax, ay)) = aspect.align else {
        return Matrix::new(sx, 0.0, 0.0, sy, x - vb.x * sx, y - vb.y * sy);
    };
    let s = if aspect.slice { sx.max(sy) } else { sx.min(sy) };
    Matrix::new(s, 0.0, 0.0, s, x + (w - vb.w * s) * ax - vb.x * s, y + (h - vb.h * s) * ay - vb.y * s)
}

fn intrinsic_size(root: &Element, vb: Option<ViewBox>) -> Result<(f64, f64), SvgError> {
    let (w, h) = (length_attr(root, "width"), length_attr(root, "height"));
    let abs = |l: Option<Length>| match l { Some(Length::Absolute(v)) => Some(v), _ => None };
    let rel = |l: Option<Length>, e: f64| match l { Some(Length::Relative(f)) => e * f, _ => e };
    let size = match (abs(w), abs(h), vb) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some(vb)) => (w, w * vb.h / vb.w),
        (None, Some(h), Some(vb)) => (h * vb.w / vb.h, h),
        (None, None, Some(vb)) => (rel(w, vb.w), rel(h, vb.h)),
        (w, h, None) => (w.unwrap_or(16.0), h.unwrap_or(16.0)),
    };
    if !(size.0 > 0.0 && size.1 > 0.0 && size.0.is_finite() && size.1.is_finite()) {
        return Err(svg_err(ErrorKind::InvalidGeometry, "svg: invalid dimensions"));
    }
    Ok(size)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum CascadeLevel { Presentation, Stylesheet, StyleAttribute }

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct CascadeKey { important: bool, level: CascadeLevel, specificity: [u32; 3], order: usize }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator { Descendant, Child }

#[derive(Debug, Default)]
struct Compound { tag: Option<String>, id: Option<String>, classes: Vec<String> }

#[derive(Debug)]
struct Selector { compounds: Vec<Compound>, combinators: Vec<Combinator>, specificity: [u32; 3] }

#[derive(Debug)]
struct Declaration { property: Property, value: Value, important: bool }

#[derive(Debug)]
struct Rule { selectors: Vec<Selector>, declarations: Vec<Declaration>, order: usize }

fn parse_stylesheet(text: &str, ids: &HashMap<String, usize>, rules: &mut Vec<Rule>) {
    let text = strip_css_comments(text);
    let mut rest = text.as_str();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rules.len() >= MAX_STYLE_RULES { return; }
        if rest.starts_with('@') {
            rest = match (rest.find(';'), rest.find('{')) {
                (Some(end), b) if b.is_none_or(|b| end < b) => &rest[end + 1..],
                (_, Some(b)) => skip_css_block(&rest[b..]),
                _ => return,
            };
            continue;
        }
        let Some(open) = rest.find('{') else { return };
        let prelude = &rest[..open];
        let body = &rest[open + 1..];
        let close = body.find('}').unwrap_or(body.len());
        rest = body.get(close + 1..).unwrap_or_default();
        if let Some(selectors) = prelude.split(',').map(parse_selector).collect::<Option<Vec<_>>>() {
            rules.push(Rule { selectors, declarations: parse_declarations(&body[..close], ids), order: 4 + rules.len() });
        }
    }
}

fn strip_css_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(s) = rest.find("/*") {
        out.push_str(&rest[..s]);
        out.push(' ');
        let after = &rest[s + 2..];
        rest = after.find("*/").map_or("", |e| &after[e + 2..]);
    }
    out.push_str(rest);
    out.replace("<!--", " ").replace("-->", " ")
}

fn skip_css_block(text: &str) -> &str {
    let mut depth = 0usize;
    for (i, ch) in text.char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => { depth = depth.saturating_sub(1); if depth == 0 { return &text[i + 1..]; } }
            _ => {}
        }
    }
    ""
}

fn parse_selector(text: &str) -> Option<Selector> {
    let bytes = text.trim().as_bytes();
    let (mut compounds, mut combinators) = (Vec::new(), Vec::new());
    let (mut cur, mut pending, mut pos) = (None::<Compound>, None::<Combinator>, 0);
    while pos < bytes.len() {
        let b = bytes[pos];
        if b.is_ascii_whitespace() || b == b'>' {
            if let Some(done) = cur.take() { compounds.push(done); }
            if b == b'>' {
                if compounds.is_empty() || pending == Some(Combinator::Child) { return None; }
                pending = Some(Combinator::Child);
            } else if pending.is_none() && !compounds.is_empty() {
                pending = Some(Combinator::Descendant);
            }
            pos += 1;
            continue;
        }
        if cur.is_none() {
            if !compounds.is_empty() { combinators.push(pending.take().unwrap_or(Combinator::Descendant)); }
            pending = None;
            cur = Some(Compound::default());
        }
        let c = cur.as_mut()?;
        pos = match b {
            b'*' if c.tag.is_none() && c.classes.is_empty() => pos + 1,
            b'.' => { let (n, next) = css_ident(bytes, pos + 1)?; c.classes.push(n); next }
            b'#' => { let (n, next) = css_ident(bytes, pos + 1)?; c.id = Some(n); next }
            _ if c.tag.is_none() && c.classes.is_empty() && c.id.is_none() => {
                let (n, next) = css_ident(bytes, pos)?; c.tag = Some(n); next
            }
            _ => return None,
        };
    }
    match cur {
        Some(done) => compounds.push(done),
        None if pending == Some(Combinator::Child) => return None,
        None => {}
    }
    if compounds.is_empty() || compounds.len() > MAX_SELECTOR_COMPOUNDS || combinators.len() + 1 != compounds.len() {
        return None;
    }
    let cnt = |v: usize| u32::try_from(v).unwrap_or(u32::MAX);
    let specificity = [
        cnt(compounds.iter().filter(|c| c.id.is_some()).count()),
        cnt(compounds.iter().map(|c| c.classes.len()).sum()),
        cnt(compounds.iter().filter(|c| c.tag.is_some()).count()),
    ];
    Some(Selector { compounds, combinators, specificity })
}

fn css_ident(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    let mut end = start;
    while bytes.get(end).is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | 0x80..=u8::MAX)) {
        end += 1;
    }
    if end == start || bytes[start].is_ascii_digit() { return None; }
    String::from_utf8(bytes[start..end].to_vec()).ok().map(|n| (n, end))
}

fn selector_matches(els: &[Element], index: usize, sel: &Selector, at: usize) -> bool {
    let (el, c) = (&els[index], &sel.compounds[at]);
    if !(c.tag.as_ref().is_none_or(|t| *t == el.name)
        && c.id.as_ref().is_none_or(|id| el.attributes.get("id") == Some(id))
        && c.classes.iter().all(|cls| el.classes.contains(cls)))
    {
        return false;
    }
    if at == 0 { return true; }
    let mut anc = el.parent;
    match sel.combinators[at - 1] {
        Combinator::Child => anc.is_some_and(|p| selector_matches(els, p, sel, at - 1)),
        Combinator::Descendant => {
            while let Some(p) = anc {
                if selector_matches(els, p, sel, at - 1) { return true; }
                anc = els[p].parent;
            }
            false
        }
    }
}

fn parse_declarations(text: &str, ids: &HashMap<String, usize>) -> Vec<Declaration> {
    let (mut pieces, mut depth, mut quote, mut start) = (Vec::new(), 0usize, None, 0);
    for (i, ch) in text.char_indices() {
        match (quote, ch) {
            (Some(q), _) if ch == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(ch),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, ';') if depth == 0 => { pieces.push(&text[start..i]); start = i + 1; }
            _ => {}
        }
    }
    pieces.push(&text[start..]);
    pieces.into_iter().filter_map(|p| {
        let (name, val) = p.split_once(':')?;
        let property = Property::from_name(&name.trim().to_ascii_lowercase())?;
        let (val, important) = match val.rfind('!') {
            Some(pos) if val[pos + 1..].trim().eq_ignore_ascii_case("important") => (val[..pos].trim(), true),
            _ => (val.trim(), false),
        };
        Some(Declaration { property, value: parse_value(property, val, ids)?, important })
    }).collect()
}

fn apply_cascade(els: &mut [Element], rules: &[Rule], ids: &HashMap<String, usize>) {
    let cascaded: Vec<_> = (0..els.len()).map(|i| specified_values(els, i, rules, ids)).collect();
    for (el, (specified, fill_key)) in els.iter_mut().zip(cascaded) {
        el.specified = specified;
        el.fill_key = fill_key;
    }
}

fn specified_values(
    els: &[Element], index: usize, rules: &[Rule], ids: &HashMap<String, usize>,
) -> (Vec<(Property, Value)>, Option<CascadeKey>) {
    let el = &els[index];
    let mut winners: Vec<(Property, CascadeKey, Value)> = Vec::new();
    let mut consider = |prop: Property, key: CascadeKey, val: Value| match winners.iter_mut().find(|w| w.0 == prop) {
        Some(w) if key >= w.1 => *w = (prop, key, val),
        Some(_) => {}
        None => winners.push((prop, key, val)),
    };
    for (order, (name, text)) in el.attributes.iter().enumerate() {
        if let Some(prop) = Property::from_name(name) {
            if let Some(val) = parse_value(prop, text, ids) {
                consider(prop, CascadeKey { important: false, level: CascadeLevel::Presentation, specificity: [0; 3], order }, val);
            }
        }
    }
    for rule in rules {
        let Some(specificity) = rule.selectors.iter()
            .filter(|s| selector_matches(els, index, s, s.compounds.len() - 1))
            .map(|s| s.specificity).max()
        else { continue };
        for d in &rule.declarations {
            consider(d.property, CascadeKey { important: d.important, level: CascadeLevel::Stylesheet, specificity, order: rule.order }, d.value.clone());
        }
    }
    if let Some(style) = el.attributes.get("style") {
        for (order, d) in parse_declarations(style, ids).into_iter().enumerate() {
            consider(d.property, CascadeKey { important: d.important, level: CascadeLevel::StyleAttribute, specificity: [0; 3], order }, d.value);
        }
    }
    let fill_key = winners.iter().find(|w| w.0 == Property::Fill).map(|w| w.1);
    (winners.into_iter().map(|(p, _, v)| (p, v)).collect(), fill_key)
}

fn palette_fill(palette: &SvgSymbolicPalette, el: &Element) -> Option<[f64; 4]> {
    let has = |cls: &str| el.classes.iter().any(|n| n == cls);
    let typed = matches!(el.kind, ElementKind::Rect | ElementKind::Circle | ElementKind::Path);
    let cands = [
        (typed, [0, 0, 1], palette.foreground),
        (has("warning"), [0, 1, 0], palette.warning),
        (has("error"), [0, 1, 0], palette.error),
        (has("success"), [0, 1, 0], palette.success),
    ];
    let (key, color) = cands.into_iter().enumerate()
        .filter(|(_, (m, _, _))| *m)
        .map(|(order, (_, specificity, c))| (CascadeKey { important: true, level: CascadeLevel::Stylesheet, specificity, order }, c))
        .max_by_key(|(k, _)| *k)?;
    if el.fill_key.is_some_and(|e| e > key) { return None; }
    let q = |v: f64| ((if v.is_finite() { v } else { 0.0 }).clamp(0.0, 1.0) * CH_MAX + 0.5).floor() / CH_MAX;
    let [r, g, b, a] = color;
    let a = if a.is_finite() { a.clamp(0.0, 1.0) } else { 0.0 };
    Some([q(r), q(g), q(b), a])
}

#[derive(Clone, Debug)]
struct Style {
    fill: Paint, fill_opacity: f64, fill_rule: PathFillRule,
    stroke: Paint, stroke_width: Length, stroke_opacity: f64,
    cap: StrokeCap, join: StrokeJoin, miter_limit: f64,
    dashes: Option<Arc<[Length]>>, dash_offset: Length,
    color: [f64; 4], visible: bool, display: bool, opacity: f64,
    stop_color: ColorValue, stop_opacity: f64,
}

impl Style {
    fn initial() -> Self {
        Self {
            fill: Paint::Color(BLACK), fill_opacity: 1.0, fill_rule: PathFillRule::NonZero,
            stroke: Paint::Disabled, stroke_width: Length::Absolute(1.0), stroke_opacity: 1.0,
            cap: StrokeCap::Butt, join: StrokeJoin::Miter, miter_limit: 4.0,
            dashes: None, dash_offset: Length::Absolute(0.0), color: BLACK,
            visible: true, display: true, opacity: 1.0,
            stop_color: ColorValue::Rgba(BLACK), stop_opacity: 1.0,
        }
    }

    fn derive(parent: &Self, specified: &[(Property, Value)]) -> Self {
        let mut s = Self { display: true, opacity: 1.0, stop_color: ColorValue::Rgba(BLACK), stop_opacity: 1.0, ..parent.clone() };
        for (prop, val) in specified { s.apply(*prop, val, parent); }
        s
    }

    fn apply(&mut self, prop: Property, val: &Value, p: &Self) {
        match (prop, val) {
            (_, Value::Inherit) => match prop {
                Property::Fill => self.fill = p.fill,
                Property::FillOpacity => self.fill_opacity = p.fill_opacity,
                Property::FillRule => self.fill_rule = p.fill_rule,
                Property::Stroke => self.stroke = p.stroke,
                Property::StrokeWidth => self.stroke_width = p.stroke_width,
                Property::StrokeOpacity => self.stroke_opacity = p.stroke_opacity,
                Property::StrokeLinecap => self.cap = p.cap,
                Property::StrokeLinejoin => self.join = p.join,
                Property::StrokeMiterlimit => self.miter_limit = p.miter_limit,
                Property::StrokeDasharray => self.dashes = p.dashes.clone(),
                Property::StrokeDashoffset => self.dash_offset = p.dash_offset,
                Property::Opacity => self.opacity = p.opacity,
                Property::Color => self.color = p.color,
                Property::Display => self.display = p.display,
                Property::Visibility => self.visible = p.visible,
                Property::StopColor => self.stop_color = p.stop_color,
                Property::StopOpacity => self.stop_opacity = p.stop_opacity,
            },
            (Property::Fill, Value::Paint(v)) => self.fill = *v,
            (Property::Stroke, Value::Paint(v)) => self.stroke = *v,
            (Property::FillOpacity, Value::Number(v)) => self.fill_opacity = *v,
            (Property::StrokeOpacity, Value::Number(v)) => self.stroke_opacity = *v,
            (Property::Opacity, Value::Number(v)) => self.opacity = *v,
            (Property::StopOpacity, Value::Number(v)) => self.stop_opacity = *v,
            (Property::StrokeMiterlimit, Value::Number(v)) => self.miter_limit = *v,
            (Property::FillRule, Value::Rule(v)) => self.fill_rule = *v,
            (Property::StrokeWidth, Value::Length(v)) => self.stroke_width = *v,
            (Property::StrokeDashoffset, Value::Length(v)) => self.dash_offset = *v,
            (Property::StrokeLinecap, Value::Cap(v)) => self.cap = *v,
            (Property::StrokeLinejoin, Value::Join(v)) => self.join = *v,
            (Property::StrokeDasharray, Value::Dashes(v)) => self.dashes = v.clone(),
            (Property::Color, Value::Color(ColorValue::Current)) => self.color = p.color,
            (Property::Color, Value::Color(ColorValue::Rgba(v))) => self.color = *v,
            (Property::StopColor, Value::Color(v)) => self.stop_color = *v,
            (Property::Display, Value::Flag(v)) => self.display = *v,
            (Property::Visibility, Value::Flag(v)) => self.visible = *v,
            _ => {}
        }
    }
}

struct Outline {
    commands: Vec<PathCommand>,
    cur: [f64; 2],
    start: [f64; 2],
    cubic_ctrl: Option<[f64; 2]>,
    quad_ctrl: Option<[f64; 2]>,
    reopen: bool,
    valid: bool,
}

impl Outline {
    fn new() -> Self {
        Self { commands: Vec::new(), cur: [0.0; 2], start: [0.0; 2], cubic_ctrl: None, quad_ctrl: None, reopen: false, valid: true }
    }
    fn push(&mut self, cmd: Option<PathCommand>) {
        match cmd { Some(c) if self.valid => self.commands.push(c), _ => self.valid = false }
    }
    fn pt(p: [f64; 2]) -> Option<PathPoint> { PathPoint::new(p[0], p[1]).ok() }
    fn begin_seg(&mut self) {
        if self.reopen { self.reopen = false; self.push(Self::pt(self.start).map(PathCommand::Move)); }
    }
    fn move_to(&mut self, p: [f64; 2]) {
        self.push(Self::pt(p).map(PathCommand::Move));
        self.cur = p; self.start = p; self.reopen = false; self.cubic_ctrl = None; self.quad_ctrl = None;
    }
    fn line_to(&mut self, p: [f64; 2]) {
        self.begin_seg();
        self.push(Self::pt(p).map(PathCommand::Line));
        self.cur = p; self.cubic_ctrl = None; self.quad_ctrl = None;
    }
    fn cubic_to(&mut self, c1: [f64; 2], c2: [f64; 2], end: [f64; 2]) {
        self.begin_seg();
        let cmd = Self::pt(c1).and_then(|control_one| Some(PathCommand::Cubic { control_one, control_two: Self::pt(c2)?, end: Self::pt(end)? }));
        self.push(cmd);
        self.cur = end; self.cubic_ctrl = Some(c2); self.quad_ctrl = None;
    }
    fn quad_to(&mut self, c: [f64; 2], end: [f64; 2]) {
        self.begin_seg();
        let cmd = Self::pt(c).and_then(|control| Some(PathCommand::Quadratic { control, end: Self::pt(end)? }));
        self.push(cmd);
        self.cur = end; self.quad_ctrl = Some(c); self.cubic_ctrl = None;
    }
    fn close(&mut self) {
        if !self.commands.is_empty() { self.push(Some(PathCommand::Close)); }
        self.cur = self.start; self.reopen = true; self.cubic_ctrl = None; self.quad_ctrl = None;
    }
    fn reflected(&self, ctrl: Option<[f64; 2]>) -> [f64; 2] {
        ctrl.map_or(self.cur, |c| [2.0 * self.cur[0] - c[0], 2.0 * self.cur[1] - c[1]])
    }

    fn arc_to(&mut self, radii: [f64; 2], degrees: f64, large: bool, sweep: bool, end: [f64; 2]) {
        let start = self.cur;
        if start == end { return; }
        let (mut rx, mut ry) = (radii[0].abs(), radii[1].abs());
        if rx == 0.0 || ry == 0.0 { self.line_to(end); return; }
        let phi = degrees.to_radians();
        let (sin_p, cos_p) = phi.sin_cos();
        let (hdx, hdy) = ((start[0] - end[0]) * 0.5, (start[1] - end[1]) * 0.5);
        let (x1, y1) = (cos_p * hdx + sin_p * hdy, -sin_p * hdx + cos_p * hdy);
        let lam = (x1 * x1) / (rx * rx) + (y1 * y1) / (ry * ry);
        if lam > 1.0 { let s = lam.sqrt(); rx *= s; ry *= s; }
        let (rx2, ry2, x12, y12) = (rx * rx, ry * ry, x1 * x1, y1 * y1);
        let denom = rx2 * y12 + ry2 * x12;
        let mut coef = ((rx2 * ry2 - denom) / denom).max(0.0).sqrt();
        if large == sweep { coef = -coef; }
        let (cx1, cy1) = (coef * rx * y1 / ry, -coef * ry * x1 / rx);
        let center = [cos_p * cx1 - sin_p * cy1 + (start[0] + end[0]) * 0.5, sin_p * cx1 + cos_p * cy1 + (start[1] + end[1]) * 0.5];
        let ang = |ux: f64, uy: f64, vx: f64, vy: f64| (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
        let (u, v) = ([(x1 - cx1) / rx, (y1 - cy1) / ry], [(-x1 - cx1) / rx, (-y1 - cy1) / ry]);
        let theta = ang(1.0, 0.0, u[0], u[1]);
        let mut delta = ang(u[0], u[1], v[0], v[1]);
        if !sweep && delta > 0.0 { delta -= TAU; } else if sweep && delta < 0.0 { delta += TAU; }
        self.elliptic_arc(center, [rx, ry], phi, theta, delta, end);
    }

    fn elliptic_arc(&mut self, c: [f64; 2], r: [f64; 2], phi: f64, theta: f64, delta: f64, end: [f64; 2]) {
        if !delta.is_finite() || !theta.is_finite() { self.valid = false; return; }
        let (sp, cp) = phi.sin_cos();
        let pt = |a: f64| { let (s, cs) = a.sin_cos(); [c[0] + r[0] * cs * cp - r[1] * s * sp, c[1] + r[0] * cs * sp + r[1] * s * cp] };
        let deriv = |a: f64| { let (s, cs) = a.sin_cos(); [-r[0] * s * cp - r[1] * cs * sp, -r[0] * s * sp + r[1] * cs * cp] };
        let segs = (delta.abs() / FRAC_PI_2).ceil().max(1.0) as usize;
        let step = delta / segs as f64;
        let f = (4.0 / 3.0) * (step / 4.0).tan();
        for seg in 0..segs {
            let from = theta + step * seg as f64;
            let to = from + step;
            let s = pt(from);
            let t = if seg + 1 == segs { end } else { pt(to) };
            let (ds, dt) = (deriv(from), deriv(to));
            self.cubic_to([s[0] + f * ds[0], s[1] + f * ds[1]], [t[0] - f * dt[0], t[1] - f * dt[1]], t);
        }
    }
}

fn parse_path_data(data: &str) -> Vec<PathCommand> {
    let (mut sc, mut out, mut prev) = (Scanner::new(data), Outline::new(), None::<u8>);
    loop {
        sc.skip_ws();
        let Some(b) = sc.peek() else { break };
        let cmd = if b.is_ascii_alphabetic() { sc.pos += 1; b } else {
            match prev { Some(b'M') => b'L', Some(b'm') => b'l', Some(b'Z' | b'z') | None => break, Some(o) => o }
        };
        if prev.is_none() && !matches!(cmd, b'M' | b'm') { break; }
        if !path_command(&mut sc, &mut out, cmd) || !out.valid { break; }
        prev = Some(cmd);
    }
    out.commands
}

fn path_command(sc: &mut Scanner<'_>, out: &mut Outline, cmd: u8) -> bool {
    let orig = if cmd.is_ascii_lowercase() { out.cur } else { [0.0; 2] };
    let off = |p: [f64; 2]| [p[0] + orig[0], p[1] + orig[1]];
    match cmd.to_ascii_uppercase() {
        b'M' => { let Some(p) = sc.pair() else { return false }; out.move_to(off(p)); }
        b'L' => { let Some(p) = sc.pair() else { return false }; out.line_to(off(p)); }
        b'H' => { let Some(x) = sc.number() else { return false }; out.line_to([x + orig[0], out.cur[1]]); }
        b'V' => { let Some(y) = sc.number() else { return false }; out.line_to([out.cur[0], y + orig[1]]); }
        b'C' => {
            let (Some(a), Some(b), Some(e)) = (sc.pair(), sc.pair(), sc.pair()) else { return false };
            out.cubic_to(off(a), off(b), off(e));
        }
        b'S' => {
            let a = out.reflected(out.cubic_ctrl);
            let (Some(b), Some(e)) = (sc.pair(), sc.pair()) else { return false };
            out.cubic_to(a, off(b), off(e));
        }
        b'Q' => {
            let (Some(c), Some(e)) = (sc.pair(), sc.pair()) else { return false };
            out.quad_to(off(c), off(e));
        }
        b'T' => {
            let c = out.reflected(out.quad_ctrl);
            let Some(e) = sc.pair() else { return false };
            out.quad_to(c, off(e));
        }
        b'A' => {
            let (Some(rx), Some(ry), Some(a), Some(lg), Some(sw), Some(e)) =
                (sc.number(), sc.number(), sc.number(), sc.flag(), sc.flag(), sc.pair()) else { return false };
            out.arc_to([rx, ry], a, lg, sw, off(e));
        }
        b'Z' => out.close(),
        _ => return false,
    }
    true
}

fn shape_outline(el: &Element, vp: Viewport) -> Option<Vec<PathCommand>> {
    let get = |n: &str, a: Axis| length_attr(el, n).map_or(0.0, |l| l.resolve(a, vp));
    let rad = |n: &str, a: Axis| length_attr(el, n).map(|l| l.resolve(a, vp)).filter(|v| *v >= 0.0);
    let mut out = Outline::new();
    match el.kind {
        ElementKind::Path => return Some(parse_path_data(el.attributes.get("d")?)),
        ElementKind::Rect => {
            let (x, y, w, h) = (get("x", Axis::H), get("y", Axis::V), get("width", Axis::H), get("height", Axis::V));
            if !(w > 0.0 && h > 0.0) { return None; }
            let (rx, ry) = match (rad("rx", Axis::H), rad("ry", Axis::V)) {
                (None, None) => (0.0, 0.0),
                (Some(r), None) | (None, Some(r)) => (r, r),
                (Some(rx), Some(ry)) => (rx, ry),
            };
            let (rx, ry) = (rx.min(w * 0.5), ry.min(h * 0.5));
            if rx > 0.0 && ry > 0.0 {
                let (r, b) = (x + w, y + h);
                out.move_to([x + rx, y]);
                out.line_to([r - rx, y]);
                out.elliptic_arc([r - rx, y + ry], [rx, ry], 0.0, -FRAC_PI_2, FRAC_PI_2, [r, y + ry]);
                out.line_to([r, b - ry]);
                out.elliptic_arc([r - rx, b - ry], [rx, ry], 0.0, 0.0, FRAC_PI_2, [r - rx, b]);
                out.line_to([x + rx, b]);
                out.elliptic_arc([x + rx, b - ry], [rx, ry], 0.0, FRAC_PI_2, FRAC_PI_2, [x, b - ry]);
                out.line_to([x, y + ry]);
                out.elliptic_arc([x + rx, y + ry], [rx, ry], 0.0, PI, FRAC_PI_2, [x + rx, y]);
                out.close();
            } else {
                out.move_to([x, y]); out.line_to([x + w, y]); out.line_to([x + w, y + h]); out.line_to([x, y + h]); out.close();
            }
        }
        ElementKind::Circle | ElementKind::Ellipse => {
            let c = [get("cx", Axis::H), get("cy", Axis::V)];
            let r = if el.kind == ElementKind::Circle {
                let v = get("r", Axis::D); [v, v]
            } else {
                match (rad("rx", Axis::H), rad("ry", Axis::V)) {
                    (Some(rx), Some(ry)) => [rx, ry],
                    (Some(v), None) | (None, Some(v)) => [v, v],
                    (None, None) => return None,
                }
            };
            if !(r[0] > 0.0 && r[1] > 0.0) { return None; }
            let start = [c[0] + r[0], c[1]];
            out.move_to(start);
            out.elliptic_arc(c, r, 0.0, 0.0, TAU, start);
            out.close();
        }
        ElementKind::Line => {
            out.move_to([get("x1", Axis::H), get("y1", Axis::V)]);
            out.line_to([get("x2", Axis::H), get("y2", Axis::V)]);
        }
        ElementKind::Polyline | ElementKind::Polygon => {
            let mut sc = Scanner::new(el.attributes.get("points").map_or("", String::as_str));
            let mut pts = Vec::new();
            while let Some(v) = sc.number() { pts.push(v); }
            let mut pairs = pts.chunks_exact(2);
            let first = pairs.next()?;
            out.move_to([first[0], first[1]]);
            for p in pairs { out.line_to([p[0], p[1]]); }
            if el.kind == ElementKind::Polygon { out.close(); }
        }
        _ => return None,
    }
    out.valid.then_some(out.commands)
}

#[derive(Clone, Copy, Debug)]
struct PixelArea { left: u32, top: u32, right: u32, bottom: u32 }

impl PixelArea {
    fn from_bounds(b: PathBounds, dims: PixelDimensions) -> Option<Self> {
        let (l, t) = (b.minimum().x().floor().max(0.0), b.minimum().y().floor().max(0.0));
        let (r, bt) = (b.maximum().x().ceil().min(f64::from(dims.width())), b.maximum().y().ceil().min(f64::from(dims.height())));
        (l < r && t < bt).then(|| Self { left: l as u32, top: t as u32, right: r as u32, bottom: bt as u32 })
    }
    fn intersects(self, o: Self) -> bool { self.left < o.right && o.left < self.right && self.top < o.bottom && o.top < self.bottom }
    fn union(self, o: Self) -> Self {
        Self { left: self.left.min(o.left), top: self.top.min(o.top), right: self.right.max(o.right), bottom: self.bottom.max(o.bottom) }
    }
}

#[derive(Debug)]
struct PendingFill { fill: VectorPaintFill, area: PixelArea, fallback: ProfiledColor }

#[derive(Clone, Copy, Debug)]
struct UseSize { w: Option<Length>, h: Option<Length> }

struct Renderer<'a> {
    doc: &'a DocumentData,
    palette: Option<&'a SvgSymbolicPalette>,
    dims: PixelDimensions,
    canvas: PathBounds,
    layers: Vec<Vec<[f32; 4]>>,
    batch: Vec<PendingFill>,
    batch_edges: usize,
    batch_stops: usize,
    use_stack: Vec<usize>,
    depth: usize,
    visits: usize,
    ops: usize,
}

impl<'a> Renderer<'a> {
    fn new(doc: &'a DocumentData, palette: Option<&'a SvgSymbolicPalette>, dims: PixelDimensions) -> Result<Self, SvgError> {
        let pt = |x, y| PathPoint::new(x, y).map_err(|_| invalid_size_err());
        let canvas = PathBounds::from_corners(pt(0.0, 0.0)?, pt(f64::from(dims.width()), f64::from(dims.height()))?)
            .ok_or_else(invalid_size_err)?;
        let pixels = usize::try_from(dims.pixel_count()).map_err(|_| invalid_size_err())?;
        Ok(Self {
            doc, palette, dims, canvas, layers: vec![vec![[0.0; 4]; pixels]],
            batch: Vec::new(), batch_edges: 0, batch_stops: 0,
            use_stack: Vec::new(), depth: 0, visits: 0, ops: 0,
        })
    }

    fn element_style(&self, index: usize, parent: &Style) -> Style {
        let el = &self.doc.elements[index];
        let mut st = Style::derive(parent, &el.specified);
        if let Some(p) = self.palette {
            if let Some(c) = palette_fill(p, el) { st.fill = Paint::Color(c); }
        }
        st
    }

    fn render_group(&mut self, st: &Style, ctm: Matrix, vp: Viewport, children: &[usize]) -> Result<(), SvgError> {
        if !(st.opacity > 0.0) { return Ok(()); }
        let layered = st.opacity < 1.0;
        if layered { self.push_layer()?; }
        for &child in children { self.render_element(child, st, ctm, vp, None)?; }
        if layered { self.pop_layer(st.opacity)?; }
        Ok(())
    }

    fn render_element(&mut self, index: usize, parent: &Style, ctm: Matrix, vp: Viewport, inst: Option<UseSize>) -> Result<(), SvgError> {
        let el = &self.doc.elements[index];
        if !el.kind.is_graphic() && !(el.kind == ElementKind::Symbol && inst.is_some()) { return Ok(()); }
        self.visits += 1;
        if self.visits > MAX_VISITED_ELEMENTS { return Err(overflow_err("svg: limit exceeded: visited elements")); }
        if self.depth >= MAX_RENDER_DEPTH { return Err(overflow_err("svg: limit exceeded: render depth")); }
        self.depth += 1;
        let res = self.render_element_body(index, parent, ctm, vp, inst);
        self.depth -= 1;
        res
    }

    fn render_element_body(&mut self, index: usize, parent: &Style, ctm: Matrix, vp: Viewport, inst: Option<UseSize>) -> Result<(), SvgError> {
        let el = &self.doc.elements[index];
        let st = self.element_style(index, parent);
        if !st.display { return Ok(()); }
        let ctm = ctm.mul(el.transform);
        match el.kind {
            ElementKind::Svg | ElementKind::Symbol => self.render_viewport(index, &st, ctm, vp, inst),
            ElementKind::Group => self.render_group(&st, ctm, vp, &el.children),
            ElementKind::Switch => {
                let chosen = el.children.iter().position(|&c| {
                    let cand = &self.doc.elements[c];
                    cand.kind.is_graphic() && !cand.attributes.contains_key("requiredExtensions")
                });
                let children = chosen.map_or(&[][..], |p| &el.children[p..=p]);
                self.render_group(&st, ctm, vp, children)
            }
            ElementKind::Use => self.render_use(index, &st, ctm, vp),
            _ => self.render_shape(index, &st, ctm, vp),
        }
    }

    fn render_viewport(&mut self, index: usize, st: &Style, ctm: Matrix, vp: Viewport, inst: Option<UseSize>) -> Result<(), SvgError> {
        let el = &self.doc.elements[index];
        let own = |n: &str| if el.kind == ElementKind::Symbol { None } else { length_attr(el, n) };
        let x = own("x").map_or(0.0, |l| l.resolve(Axis::H, vp));
        let y = own("y").map_or(0.0, |l| l.resolve(Axis::V, vp));
        let w = inst.and_then(|s| s.w).or_else(|| own("width")).unwrap_or(Length::Relative(1.0)).resolve(Axis::H, vp);
        let h = inst.and_then(|s| s.h).or_else(|| own("height")).unwrap_or(Length::Relative(1.0)).resolve(Axis::V, vp);
        if !(w > 0.0 && h > 0.0) { return Ok(()); }
        let (tf, inner) = match el.attributes.get("viewBox").and_then(|t| parse_view_box(t)) {
            Some(vb) => (viewport_transform(vb, parse_aspect_ratio(el.attributes.get("preserveAspectRatio")), x, y, w, h), Viewport { w: vb.w, h: vb.h }),
            None => (Matrix::translation(x, y), Viewport { w, h }),
        };
        self.render_group(st, ctm.mul(tf), inner, &el.children)
    }

    fn render_use(&mut self, index: usize, st: &Style, ctm: Matrix, vp: Viewport) -> Result<(), SvgError> {
        let el = &self.doc.elements[index];
        let Some(target) = self.doc.reference(el) else { return Ok(()) };
        if self.use_stack.contains(&target) || self.use_stack.len() >= MAX_USE_DEPTH
            || self.doc.is_ancestor(target, index) || !(st.opacity > 0.0)
        {
            return Ok(());
        }
        let x = length_attr(el, "x").map_or(0.0, |l| l.resolve(Axis::H, vp));
        let y = length_attr(el, "y").map_or(0.0, |l| l.resolve(Axis::V, vp));
        let size = UseSize { w: length_attr(el, "width"), h: length_attr(el, "height") };
        let layered = st.opacity < 1.0;
        if layered { self.push_layer()?; }
        self.use_stack.push(target);
        let res = self.render_element(target, st, ctm.mul(Matrix::translation(x, y)), vp, Some(size));
        self.use_stack.pop();
        res?;
        if layered { self.pop_layer(st.opacity)?; }
        Ok(())
    }

    fn render_shape(&mut self, index: usize, st: &Style, ctm: Matrix, vp: Viewport) -> Result<(), SvgError> {
        if !st.visible || !(st.opacity > 0.0) || !ctm.is_invertible() { return Ok(()); }
        let el = &self.doc.elements[index];
        let Some(cmds) = shape_outline(el, vp) else { return Ok(()) };
        if cmds.is_empty() { return Ok(()); }
        let Ok(outline) = PathSnapshot::from_commands(cmds) else { return Ok(()) };
        let sw = st.stroke_width.resolve(Axis::D, vp);
        let stroked = sw >= MIN_STROKE_LENGTH && sw <= MAX_STROKE_LENGTH && st.stroke != Paint::Disabled;
        let filled = el.kind != ElementKind::Line && st.fill != Paint::Disabled;
        let layered = st.opacity < 1.0 && stroked && filled;
        let op = if layered { 1.0 } else { st.opacity };
        let bounds = outline.curve_bounds();
        let ctx = |po: f64| PaintContext { current_color: st.color, opacity: po * op, bounds, ctm, viewport: vp };
        let fill = if el.kind == ElementKind::Line { None } else { self.doc.resolve_paint(st.fill, &ctx(st.fill_opacity)) };
        let stroke = if stroked { self.doc.resolve_paint(st.stroke, &ctx(st.stroke_opacity)) } else { None };
        if layered { self.push_layer()?; }
        if let Some(paint) = fill { self.fill_outline(&outline, st.fill_rule, paint, ctm)?; }
        if let Some(paint) = stroke { self.stroke_outline(&outline, stroke_options(st, sw, vp), paint, ctm)?; }
        if layered { self.pop_layer(st.opacity)?; }
        Ok(())
    }

    fn fill_outline(&mut self, outline: &PathSnapshot, rule: PathFillRule, paint: PreparedPaint, ctm: Matrix) -> Result<(), SvgError> {
        let Some(dev) = ctm.vector().and_then(|tf| outline.transformed(tf).ok()) else { return Ok(()) };
        match self.device_geometry(|tol| dev.flatten(FlattenOptions { tolerance: tol, ..FlattenOptions::default() }).ok())? {
            Some((path, area)) => self.enqueue(path, rule, paint, area),
            None => Ok(()),
        }
    }

    fn stroke_outline(&mut self, outline: &PathSnapshot, opts: StrokeOptions, paint: PreparedPaint, ctm: Matrix) -> Result<(), SvgError> {
        let Some(tf) = ctm.vector() else { return Ok(()) };
        let scale = ctm.norm();
        let geom = self.device_geometry(|tol| {
            let utol = (tol / scale).max(MIN_PATH_FLATTEN_TOLERANCE);
            let flat = outline.flatten(FlattenOptions { tolerance: utol, ..FlattenOptions::default() }).ok()?;
            let mut o = StrokeOptions { arc_tolerance: utol.max(MIN_STROKE_ARC_TOLERANCE), ..opts.clone() };
            if o.dash.as_ref().is_some_and(|d| polyline_length(&flat) / d.cycle() * d.intervals().len() as f64 > MAX_DASH_SEGMENTS) {
                o.dash = None;
            }
            StrokeGeometry::prepare(&flat, &o).ok()?.into_flattened().transformed(tf).ok()
        })?;
        match geom {
            Some((path, area)) => self.enqueue(path, PathFillRule::NonZero, paint, area),
            None => Ok(()),
        }
    }

    fn device_geometry(&self, build: impl Fn(f64) -> Option<FlattenedPath>) -> Result<Option<(FlattenedPath, PixelArea)>, SvgError> {
        let mut tol = DEVICE_FLATTEN_TOL;
        for _ in 0..=MAX_TOLERANCE_RETRIES {
            let Some(path) = build(tol) else { return Ok(None) };
            let Some(b) = path.bounds() else { return Ok(None) };
            let Some(area) = PixelArea::from_bounds(b, self.dims) else { return Ok(None) };
            let inside = b.minimum().x() >= 0.0 && b.minimum().y() >= 0.0
                && b.maximum().x() <= self.canvas.maximum().x() && b.maximum().y() <= self.canvas.maximum().y();
            let path = if inside { path } else { match path.clipped_fill(self.canvas) { Ok(p) => p, Err(_) => return Ok(None) } };
            let edges = path.fill_edge_count();
            if edges == 0 { return Ok(None); }
            if edges <= MAX_VECTOR_GPU_EDGES { return Ok(Some((path, area))); }
            tol *= 2.0;
        }
        Err(overflow_err("svg: limit exceeded: path edges"))
    }

    fn enqueue(&mut self, path: FlattenedPath, rule: PathFillRule, paint: PreparedPaint, area: PixelArea) -> Result<(), SvgError> {
        self.ops += 1;
        if self.ops > MAX_PAINT_OPS { return Err(overflow_err("svg: limit exceeded: paint operations")); }
        let edges = path.fill_edge_count();
        if self.batch.iter().any(|p| p.area.intersects(area))
            || self.batch.len() >= MAX_VECTOR_FILL_JOBS
            || self.batch_edges + edges > MAX_VECTOR_GPU_EDGES
            || self.batch_stops + paint.stops > MAX_VECTOR_SCENE_GRADIENT_STOPS
        {
            self.flush()?;
        }
        self.batch_edges += edges;
        self.batch_stops += paint.stops;
        self.batch.push(PendingFill {
            fill: VectorPaintFill { path: Arc::new(path), paint: paint.paint, rule },
            area,
            fallback: paint.fallback,
        });
        Ok(())
    }

    fn flush(&mut self) -> Result<(), SvgError> {
        let pending = std::mem::take(&mut self.batch);
        self.batch_edges = 0;
        self.batch_stops = 0;
        self.draw(pending)
    }

    fn draw(&mut self, pending: Vec<PendingFill>) -> Result<(), SvgError> {
        let Some(area) = pending.iter().map(|f| f.area).reduce(PixelArea::union) else { return Ok(()) };
        let tf = VectorTransform::translation(-f64::from(area.left), -f64::from(area.top)).map_err(|_| coord_limit_err())?;
        let fills = pending.iter().map(|f| translated_fill(f, tf)).collect::<Result<Vec<_>, _>>()?;
        let dims = PixelDimensions::new(area.right - area.left, area.bottom - area.top).map_err(|_| invalid_size_err())?;
        let prepared = VectorScene::prepare_paints(dims, RgbaPixel::TRANSPARENT, RgbProfile::Srgb, VectorCoverage::FourSamples, &fills);
        let recoverable = |e: &ToolkitError| {
            let s = format!("{e:?}");
            s.contains("Gradient") || s.contains("gradient") || s.contains("PaintUnsupported") || s.contains("paint unsupported")
        };
        let solid = matches!(pending.first().map(|f| &f.fill.paint), Some(VectorPaint::Solid(_)));
        match prepared {
            Ok(scene) => {
                let surface = render_vector_cpu(&scene)
                    .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("svg: raster: {:?}", e.to_string())))?;
                self.composite(&surface, area);
                Ok(())
            }
            Err(ref e) if recoverable(e) && pending.len() > 1 => {
                for fill in pending { self.draw(vec![fill])?; }
                Ok(())
            }
            Err(ref e) if recoverable(e) && !solid => {
                let fills = pending.into_iter().map(|mut f| { f.fill.paint = VectorPaint::Solid(f.fallback); f }).collect();
                self.draw(fills)
            }
            Err(e) => Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("svg: scene: {e:?}"))),
        }
    }

    fn composite(&mut self, surface: &CpuSurface, area: PixelArea) {
        let (w, aw) = (self.dims.width() as usize, (area.right - area.left) as usize);
        let Some(layer) = self.layers.last_mut() else { return };
        for (off, px) in surface.pixels().iter().enumerate() {
            if px.alpha == 0 { continue; }
            let (x, y) = (area.left as usize + off % aw, area.top as usize + off / aw);
            let a = f32::from(px.alpha) / CH_MAX_F32;
            let src = [f32::from(px.red) / CH_MAX_F32 * a, f32::from(px.green) / CH_MAX_F32 * a, f32::from(px.blue) / CH_MAX_F32 * a, a];
            if let Some(dst) = layer.get_mut(y * w + x) {
                for (c, v) in dst.iter_mut().zip(src) { *c = v + *c * (1.0 - a); }
            }
        }
    }

    fn push_layer(&mut self) -> Result<(), SvgError> {
        self.flush()?;
        let px = self.dims.pixel_count();
        if self.layers.len() > MAX_LAYER_DEPTH || (self.layers.len() as u64 + 1).saturating_mul(px) > MAX_LAYER_PIXELS {
            return Err(overflow_err("svg: limit exceeded: opacity layers"));
        }
        let n = usize::try_from(px).map_err(|_| invalid_size_err())?;
        self.layers.push(vec![[0.0; 4]; n]);
        Ok(())
    }

    fn pop_layer(&mut self, opacity: f64) -> Result<(), SvgError> {
        self.flush()?;
        if self.layers.len() < 2 { return Ok(()); }
        let (Some(layer), Some(dst)) = (self.layers.pop(), self.layers.last_mut()) else { return Ok(()) };
        let op = opacity.clamp(0.0, 1.0) as f32;
        for (d, s) in dst.iter_mut().zip(layer) {
            let a = s[3] * op;
            for (c, v) in d.iter_mut().zip(s) { *c = v * op + *c * (1.0 - a); }
        }
        Ok(())
    }

    fn finish(mut self) -> Result<ImagePixels, SvgError> {
        self.flush()?;
        let layer = std::mem::take(&mut self.layers).into_iter().next().ok_or_else(invalid_size_err)?;
        let pixels = layer.into_iter().map(unpremultiply).collect();
        let surface = CpuSurface::from_pixels(self.dims, pixels).map_err(|_| invalid_size_err())?;
        Ok(ImagePixels::new(surface, RgbProfile::Srgb))
    }
}

fn coord_limit_err() -> SvgError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("svg: scene: {:?}", overflow_err("vector render: coordinate limit")))
}

fn translated_fill(fill: &PendingFill, tf: VectorTransform) -> Result<VectorPaintFill, SvgError> {
    fill.fill.transformed(tf)
        .or_else(|_| VectorPaintFill { path: Arc::clone(&fill.fill.path), paint: VectorPaint::Solid(fill.fallback), rule: fill.fill.rule }.transformed(tf))
        .map_err(|_| coord_limit_err())
}

fn unpremultiply([r, g, b, a]: [f32; 4]) -> RgbaPixel {
    let a = a.clamp(0.0, 1.0);
    if !(a > 0.0) { return RgbaPixel::TRANSPARENT; }
    let ch = |v: f32| ((v / a).clamp(0.0, 1.0) * CH_MAX_F32).round() as u8;
    RgbaPixel::new(ch(r), ch(g), ch(b), (a * CH_MAX_F32).round() as u8)
}

fn stroke_options(st: &Style, width: f64, vp: Viewport) -> StrokeOptions {
    let dash = st.dashes.as_ref().and_then(|lens| {
        let vals: Vec<f64> = lens.iter().map(|l| l.resolve(Axis::D, vp)).collect();
        if vals.iter().any(|v| !(*v >= 0.0)) || !(vals.iter().sum::<f64>() > 0.0) { return None; }
        let iv: Vec<f64> = vals.into_iter().map(|v| v.max(MIN_STROKE_LENGTH)).collect();
        StrokeDash::new(&iv, st.dash_offset.resolve(Axis::D, vp)).ok()
    });
    StrokeOptions { width, cap: st.cap, join: st.join, miter_limit: st.miter_limit, arc_tolerance: DEVICE_FLATTEN_TOL, dash }
}

fn polyline_length(path: &FlattenedPath) -> f64 {
    (0..path.contours().len())
        .filter_map(|i| path.contour_points(i))
        .flat_map(|pts| pts.windows(2))
        .map(|p| (p[1].x() - p[0].x()).hypot(p[1].y() - p[0].y()))
        .sum()
}

fn decode_input(input: &[u8]) -> Result<String, SvgError> {
    if input.len() > MAX_SVG_BYTES { return Err(svg_err(ErrorKind::InvalidArgument, "svg: too large")); }
    if let Some(body) = input.strip_prefix(&[0xef, 0xbb, 0xbf][..]) {
        return decode_utf8_or_latin1(body);
    }
    if let Some(body) = input.strip_prefix(&[0xff, 0xfe][..]) { return decode_utf16(body, u16::from_le_bytes); }
    if let Some(body) = input.strip_prefix(&[0xfe, 0xff][..]) { return decode_utf16(body, u16::from_be_bytes); }
    decode_utf8_or_latin1(input)
}

fn decode_utf8_or_latin1(body: &[u8]) -> Result<String, SvgError> {
    match std::str::from_utf8(body) {
        Ok(t) => Ok(t.to_owned()),
        Err(_) if declares_latin1(body) => Ok(body.iter().map(|&b| char::from(b)).collect()),
        Err(_) => Err(svg_err(ErrorKind::InvalidText, "svg: encoding")),
    }
}

fn decode_utf16(body: &[u8], combine: fn([u8; 2]) -> u16) -> Result<String, SvgError> {
    let units = body.chunks_exact(2);
    if !units.remainder().is_empty() { return Err(svg_err(ErrorKind::InvalidText, "svg: encoding")); }
    char::decode_utf16(units.map(|p| combine([p[0], p[1]])))
        .collect::<Result<String, _>>()
        .map_err(|_| svg_err(ErrorKind::InvalidText, "svg: encoding"))
}

fn declares_latin1(body: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&body[..body.len().min(SNIFF_BYTES)]);
    let Some(decl) = head.strip_prefix("<?xml") else { return false };
    let decl = decl.find("?>").map_or(decl, |e| &decl[..e]);
    let Some(pos) = decl.find("encoding") else { return false };
    let val = decl[pos + 8..].trim_start().trim_start_matches('=').trim_start()
        .trim_start_matches(['"', '\'']).split(['"', '\'']).next().unwrap_or_default().to_ascii_lowercase();
    LATIN1_ENCODINGS.contains(&val.as_str())
}

fn prepare_markup(text: &str) -> Result<String, SvgError> {
    let mut out = String::with_capacity(text.len());
    let mut entities: Vec<(String, String)> = Vec::new();
    let mut rest = text;
    while let Some(pos) = rest.find(['<', '&']) {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        if rest.starts_with("<![CDATA[") {
            let end = rest.find("]]>").map_or(rest.len(), |e| e + 3);
            out.push_str(&rest[..end]);
            rest = &rest[end..];
        } else if rest.starts_with("<!--") {
            rest = rest[4..].find("-->").map_or("", |e| &rest[7 + e..]);
        } else if rest.starts_with("<?") {
            rest = rest.find("?>").map_or("", |e| &rest[e + 2..]);
        } else if rest.starts_with("<!DOCTYPE") {
            let Some((end, subset)) = doctype_extent(rest) else {
                return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument,
                    format!("svg: xml (offset={:?}, reason={:?})", text.len() - rest.len(), "unterminated doctype")));
            };
            if let Some(sub) = subset { parse_entities(sub, &mut entities); }
            rest = &rest[end..];
        } else if let Some((val, len)) = entity_ref(rest, &entities) {
            out.push_str(val);
            rest = &rest[len..];
        } else {
            out.push_str(&rest[..1]);
            rest = &rest[1..];
        }
        if out.len() > MAX_SVG_BYTES { return Err(svg_err(ErrorKind::InvalidArgument, "svg: too large")); }
    }
    out.push_str(rest);
    if out.len() > MAX_SVG_BYTES { return Err(svg_err(ErrorKind::InvalidArgument, "svg: too large")); }
    Ok(out)
}

fn doctype_extent(text: &str) -> Option<(usize, Option<&str>)> {
    let (mut quote, mut sub_start, mut subset) = (None, None, None);
    for (i, &b) in text.as_bytes().iter().enumerate().skip(9) {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None => match b {
                b'"' | b'\'' => quote = Some(b),
                b'[' if sub_start.is_none() => sub_start = Some(i + 1),
                b']' if subset.is_none() => { if let Some(s) = sub_start { subset = Some(&text[s..i]); } }
                b'>' if sub_start.is_none() || subset.is_some() => return Some((i + 1, subset)),
                _ => {}
            },
        }
    }
    None
}

fn parse_entities(subset: &str, entities: &mut Vec<(String, String)>) {
    let mut rest = subset;
    while let Some(pos) = rest.find("<!ENTITY") {
        rest = rest[pos + 8..].trim_start();
        if rest.starts_with('%') { continue; }
        let name_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let name = &rest[..name_end];
        let after = rest[name_end..].trim_start();
        let Some(q) = after.chars().next().filter(|&c| c == '"' || c == '\'') else { rest = after; continue };
        let body = &after[1..];
        let Some(end) = body.find(q) else { return };
        let val = expand_entities(&body[..end], entities);
        if entities.len() < MAX_ENTITY_DEFS && !name.is_empty() && val.len() <= MAX_ENTITY_VAL_BYTES
            && !entities.iter().any(|(k, _)| k == name)
        {
            entities.push((name.to_owned(), val));
        }
        rest = &body[end + 1..];
    }
}

fn expand_entities(text: &str, entities: &[(String, String)]) -> String {
    let (mut out, mut rest) = (String::with_capacity(text.len()), text);
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        match entity_ref(rest, entities) {
            Some((v, len)) => { out.push_str(v); rest = &rest[len..]; }
            None => { out.push('&'); rest = &rest[1..]; }
        }
        if out.len() > MAX_ENTITY_VAL_BYTES { break; }
    }
    out.push_str(rest);
    out
}

fn entity_ref<'e>(text: &str, entities: &'e [(String, String)]) -> Option<(&'e str, usize)> {
    let name = text.strip_prefix('&')?;
    let end = name.find(';')?;
    if end > MAX_ENTITY_NAME_BYTES { return None; }
    let name = &name[..end];
    entities.iter().find(|(k, _)| k == name).map(|(_, v)| (v.as_str(), end + 2))
}

fn sniff_text(prefix: &[u8]) -> String {
    let utf16 = |body: &[u8], f: fn([u8; 2]) -> u16| {
        char::decode_utf16(body.chunks_exact(2).map(|p| f([p[0], p[1]])))
            .map(|u| u.unwrap_or(char::REPLACEMENT_CHARACTER)).collect()
    };
    if let Some(b) = prefix.strip_prefix(&[0xff, 0xfe][..]) { return utf16(b, u16::from_le_bytes); }
    if let Some(b) = prefix.strip_prefix(&[0xfe, 0xff][..]) { return utf16(b, u16::from_be_bytes); }
    String::from_utf8_lossy(prefix.strip_prefix(&[0xef, 0xbb, 0xbf][..]).unwrap_or(prefix)).into_owned()
}

fn skip_prolog(text: &str) -> Option<&str> {
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.starts_with("<!--") { rest = &rest[rest.find("-->")? + 3..]; }
        else if rest.starts_with("<?") { rest = &rest[rest.find("?>")? + 2..]; }
        else if rest.starts_with("<!DOCTYPE") { rest = &rest[doctype_extent(rest)?.0..]; }
        else { return Some(rest); }
    }
}

fn root_name_is_svg(rest: &str) -> bool {
    let Some(tag) = rest.strip_prefix('<') else { return false };
    let end = tag.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))).unwrap_or(tag.len());
    tag[..end].rsplit(':').next() == Some("svg")
}
