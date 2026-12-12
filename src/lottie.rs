//! A Lottie renderer for Telegram's animated stickers and emoji (`.tgs`: gzipped
//! Lottie JSON, https://core.telegram.org/stickers#animated-stickers). Telegram
//! Desktop plays them with rlottie (`lib_lottie`); this covers the TGS profile:
//! shape, null, solid, and precomp layers with parenting, groups, paths, rectangles,
//! ellipses, fills, strokes, linear and radial gradients, trim paths, layer masks,
//! and alpha mattes. Expressions, images, and text are outside the TGS profile.

use std::{collections::HashMap, io::Read as _};

use serde_json::Value;
use tiny_skia::{
    Color, FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Mask, MaskType, Paint, Path,
    PathBuilder, Pixmap, Point, RadialGradient, Rect, Shader, SpreadMode, Stroke, StrokeDash,
    Transform,
};

/// Telegram caps TGS stickers at 64 KB gzipped and 180 frames.
const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;

pub(crate) struct Animation {
    pub width: f32,
    pub height: f32,
    pub frame_rate: f32,
    pub in_point: f32,
    pub out_point: f32,
    layers: Vec<Layer>,
    assets: HashMap<String, Vec<Layer>>,
}

impl Animation {
    /// Parses `.tgs` bytes (gzip) or plain Lottie JSON.
    pub(crate) fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let json = if bytes.starts_with(&[0x1f, 0x8b]) {
            let mut out = Vec::new();
            flate2::read::GzDecoder::new(bytes)
                .take(MAX_JSON_BYTES as u64 + 1)
                .read_to_end(&mut out)
                .ok()?;
            (out.len() <= MAX_JSON_BYTES).then_some(out)?
        } else {
            bytes.to_vec()
        };
        let root: Value = serde_json::from_slice(&json).ok()?;
        let assets = root
            .get("assets")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|asset| {
                Some((
                    asset.get("id")?.as_str()?.to_owned(),
                    parse_layers(asset.get("layers")?),
                ))
            })
            .collect();
        let animation = Self {
            width: num(&root, "w")?,
            height: num(&root, "h")?,
            frame_rate: num(&root, "fr").filter(|fr| *fr > 0.)?,
            in_point: num(&root, "ip").unwrap_or(0.),
            out_point: num(&root, "op")?,
            layers: parse_layers(root.get("layers")?),
            assets,
        };
        (animation.width > 0. && animation.height > 0. && animation.out_point > animation.in_point)
            .then_some(animation)
    }

    pub(crate) fn frame_count(&self) -> usize {
        (self.out_point - self.in_point).ceil().max(1.) as usize
    }

    /// Renders frame `index` (from `in_point`) into a premultiplied RGBA pixmap.
    pub(crate) fn render(&self, index: usize, width: u32, height: u32) -> Option<Pixmap> {
        let mut pixmap = Pixmap::new(width, height)?;
        let frame = self.in_point + index as f32;
        let base = Transform::from_scale(width as f32 / self.width, height as f32 / self.height);
        self.render_layers(&self.layers, frame, base, &mut pixmap, None, 0);
        Some(pixmap)
    }

    fn render_layers(
        &self,
        layers: &[Layer],
        frame: f32,
        base: Transform,
        pixmap: &mut Pixmap,
        clip: Option<&Mask>,
        depth: usize,
    ) {
        if depth > 8 {
            return;
        }
        let by_index: HashMap<i64, &Layer> = layers
            .iter()
            .filter_map(|layer| Some((layer.index?, layer)))
            .collect();
        // Lottie lists layers top to bottom.
        for (position, layer) in layers.iter().enumerate().rev() {
            if layer.hidden
                || layer.is_matte_source
                || frame < layer.in_point
                || frame >= layer.out_point
            {
                continue;
            }
            let matrix = base.pre_concat(layer_matrix(layer, &by_index, frame, 0));
            let opacity = layer.transform.opacity.at(frame) / 100.;
            if opacity <= 0. {
                continue;
            }
            let mut own_mask = layer_mask(layer, frame, matrix, pixmap.width(), pixmap.height());
            if let Some(matte_type) = layer.matte {
                let Some(source) = position.checked_sub(1).and_then(|i| layers.get(i)) else {
                    continue;
                };
                let Some(mut matte_pixmap) = Pixmap::new(pixmap.width(), pixmap.height()) else {
                    continue;
                };
                let source_matrix = base.pre_concat(layer_matrix(source, &by_index, frame, 0));
                let source_opacity = source.transform.opacity.at(frame) / 100.;
                self.render_layer_content(
                    source,
                    frame,
                    source_matrix,
                    source_opacity,
                    &mut matte_pixmap,
                    None,
                    depth,
                );
                let mut matte = Mask::from_pixmap(matte_pixmap.as_ref(), MaskType::Alpha);
                if matte_type == 2 {
                    matte.invert();
                }
                own_mask = Some(match own_mask {
                    Some(existing) => intersect(existing, &matte),
                    None => matte,
                });
            }
            let combined = match (own_mask, clip) {
                (Some(mask), Some(clip)) => Some(intersect(mask, clip)),
                (Some(mask), None) => Some(mask),
                (None, Some(clip)) => Some(clip.clone()),
                (None, None) => None,
            };
            self.render_layer_content(
                layer,
                frame,
                matrix,
                opacity,
                pixmap,
                combined.as_ref(),
                depth,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_layer_content(
        &self,
        layer: &Layer,
        frame: f32,
        matrix: Transform,
        opacity: f32,
        pixmap: &mut Pixmap,
        mask: Option<&Mask>,
        depth: usize,
    ) {
        match &layer.content {
            LayerContent::Shapes(shapes) => {
                let mut ctx = DrawContext {
                    pixmap,
                    mask,
                    frame,
                };
                render_group(shapes, matrix, opacity, &[], &mut ctx);
            }
            LayerContent::Solid {
                color,
                width,
                height,
            } => {
                if let Some(rect) = Rect::from_xywh(0., 0., *width, *height) {
                    let mut paint = Paint::default();
                    paint.set_color(with_opacity(*color, opacity));
                    paint.anti_alias = true;
                    pixmap.fill_path(
                        &PathBuilder::from_rect(rect),
                        &paint,
                        FillRule::Winding,
                        matrix,
                        mask,
                    );
                }
            }
            LayerContent::Precomp(id) => {
                if let Some(layers) = self.assets.get(id) {
                    let local = (frame - layer.start_time) / layer.stretch;
                    self.render_layers(layers, local, matrix, pixmap, mask, depth + 1);
                }
            }
            LayerContent::Null => {}
        }
    }
}

fn intersect(mut mask: Mask, other: &Mask) -> Mask {
    for (a, b) in mask.data_mut().iter_mut().zip(other.data()) {
        *a = ((u16::from(*a) * u16::from(*b) + 127) / 255) as u8;
    }
    mask
}

fn layer_matrix(
    layer: &Layer,
    by_index: &HashMap<i64, &Layer>,
    frame: f32,
    depth: usize,
) -> Transform {
    let own = layer.transform.matrix(frame);
    match layer.parent.and_then(|parent| by_index.get(&parent)) {
        Some(parent) if depth < 16 => {
            layer_matrix(parent, by_index, frame, depth + 1).pre_concat(own)
        }
        _ => own,
    }
}

/// `masksProperties` in add, subtract, and intersect modes.
fn layer_mask(
    layer: &Layer,
    frame: f32,
    matrix: Transform,
    width: u32,
    height: u32,
) -> Option<Mask> {
    if layer.masks.is_empty() {
        return None;
    }
    let mut mask = Mask::new(width, height)?;
    for (index, entry) in layer.masks.iter().enumerate() {
        let Some(path) = entry.path.at(frame).to_path() else {
            continue;
        };
        let mut shape = Mask::new(width, height)?;
        shape.fill_path(&path, FillRule::Winding, true, matrix);
        if entry.inverted {
            shape.invert();
        }
        let opacity = (entry.opacity.at(frame) / 100.).clamp(0., 1.);
        match entry.mode {
            MaskMode::Add => {
                for (a, b) in mask.data_mut().iter_mut().zip(shape.data()) {
                    let b = f32::from(*b) * opacity;
                    *a = (f32::from(*a) + b * (1. - f32::from(*a) / 255.)).min(255.) as u8;
                }
            }
            MaskMode::Subtract => {
                if index == 0 {
                    mask.data_mut().fill(255);
                }
                for (a, b) in mask.data_mut().iter_mut().zip(shape.data()) {
                    *a = (f32::from(*a) * (1. - f32::from(*b) * opacity / 255.)) as u8;
                }
            }
            MaskMode::Intersect => {
                if index == 0 {
                    mask.data_mut().fill(255);
                }
                for (a, b) in mask.data_mut().iter_mut().zip(shape.data()) {
                    *a = (f32::from(*a) * f32::from(*b) * opacity / 255.) as u8;
                }
            }
            MaskMode::None => {}
        }
    }
    Some(mask)
}

struct DrawContext<'a> {
    pixmap: &'a mut Pixmap,
    mask: Option<&'a Mask>,
    frame: f32,
}

#[derive(Clone, Copy)]
struct TrimState {
    start: f32,
    end: f32,
    offset: f32,
}

/// Renders a shape group. Items are listed top to bottom; each fill or stroke
/// paints every path above it in the group, nested groups included, at its own
/// depth. Trim paths above a style shorten the strokes it draws.
fn render_group(
    items: &[Shape],
    parent: Transform,
    opacity: f32,
    trims: &[TrimState],
    ctx: &mut DrawContext,
) {
    let frame = ctx.frame;
    let (matrix, opacity) = match items.iter().find_map(|item| match item {
        Shape::Transform(transform) => Some(transform),
        _ => None,
    }) {
        Some(transform) => (
            parent.pre_concat(transform.matrix(frame)),
            opacity * transform.opacity.at(frame) / 100.,
        ),
        None => (parent, opacity),
    };
    if opacity <= 0. {
        return;
    }
    let mut trims = trims.to_vec();
    for item in items {
        if let Shape::Trim { start, end, offset } = item {
            trims.push(TrimState {
                start: start.at(frame),
                end: end.at(frame),
                offset: offset.at(frame),
            });
        }
    }
    for (index, item) in items.iter().enumerate().rev() {
        match item {
            Shape::Group { items, hidden } if !*hidden => {
                render_group(items, matrix, opacity, &trims, ctx);
            }
            Shape::Fill {
                color,
                opacity: fill_opacity,
                rule,
            } => {
                let mut path = PathBuilder::new();
                collect_paths(&items[..index], Transform::identity(), frame, &mut path);
                let Some(path) = path.finish() else {
                    continue;
                };
                let alpha = opacity * fill_opacity.at(frame) / 100.;
                let mut paint = Paint::default();
                paint.set_color(with_opacity(color_at(color, frame), alpha));
                paint.anti_alias = true;
                ctx.pixmap.fill_path(&path, &paint, *rule, matrix, ctx.mask);
            }
            Shape::GradientFill(gradient) => {
                let mut path = PathBuilder::new();
                collect_paths(&items[..index], Transform::identity(), frame, &mut path);
                let (Some(path), Some(shader)) = (path.finish(), gradient.shader(frame, opacity))
                else {
                    continue;
                };
                let paint = Paint {
                    shader,
                    anti_alias: true,
                    ..Paint::default()
                };
                ctx.pixmap
                    .fill_path(&path, &paint, gradient.rule, matrix, ctx.mask);
            }
            Shape::Stroke(stroke) => {
                let mut path = PathBuilder::new();
                collect_paths(&items[..index], Transform::identity(), frame, &mut path);
                let Some(path) = path.finish() else {
                    continue;
                };
                let alpha = opacity * stroke.opacity.at(frame) / 100.;
                let shader = match &stroke.gradient {
                    Some(gradient) => gradient.shader(frame, alpha / 1f32.max(alpha)),
                    None => Some(Shader::SolidColor(with_opacity(
                        color_at(&stroke.color, frame),
                        alpha,
                    ))),
                };
                let Some(shader) = shader else {
                    continue;
                };
                let paint = Paint {
                    shader,
                    anti_alias: true,
                    ..Paint::default()
                };
                let mut style = Stroke {
                    width: stroke.width.at(frame).max(0.),
                    line_cap: stroke.cap,
                    line_join: stroke.join,
                    miter_limit: stroke.miter_limit,
                    ..Stroke::default()
                };
                if style.width <= 0. {
                    continue;
                }
                if let Some(dash) = trim_dash(&path, &trims) {
                    match dash {
                        Some(dash) => style.dash = Some(dash),
                        None => continue,
                    }
                }
                ctx.pixmap
                    .stroke_path(&path, &paint, &style, matrix, ctx.mask);
            }
            _ => {}
        }
    }
}

/// Telegram's trim paths shorten strokes: a dash covering `[start, end]` of the
/// path length. `Some(None)` means the trim hides the stroke entirely.
fn trim_dash(path: &Path, trims: &[TrimState]) -> Option<Option<StrokeDash>> {
    let trim = trims.last()?;
    let mut start = trim.start.clamp(0., 100.) / 100.;
    let mut end = trim.end.clamp(0., 100.) / 100.;
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    if start <= 0. && end >= 1. {
        return None;
    }
    let length = path_length(path);
    let visible = (end - start) * length;
    if visible <= 0.01 || length <= 0. {
        return Some(None);
    }
    let shift = (trim.offset / 360.).rem_euclid(1.);
    let phase = ((start + shift) * length).rem_euclid(length);
    Some(StrokeDash::new(
        vec![visible, (length - visible).max(0.01)],
        phase,
    ))
}

fn path_length(path: &Path) -> f32 {
    use tiny_skia::PathSegment;
    let mut length = 0.;
    let mut last = Point::zero();
    let mut start = Point::zero();
    let distance = |a: Point, b: Point| ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt();
    for segment in path.segments() {
        match segment {
            PathSegment::MoveTo(point) => {
                last = point;
                start = point;
            }
            PathSegment::LineTo(point) => {
                length += distance(last, point);
                last = point;
            }
            PathSegment::QuadTo(c, point) => {
                length += flattened(|t| quad(last, c, point, t));
                last = point;
            }
            PathSegment::CubicTo(c1, c2, point) => {
                length += flattened(|t| cubic(last, c1, c2, point, t));
                last = point;
            }
            PathSegment::Close => {
                length += distance(last, start);
                last = start;
            }
        }
    }
    length
}

fn flattened(at: impl Fn(f32) -> Point) -> f32 {
    const STEPS: usize = 16;
    let mut length = 0.;
    let mut previous = at(0.);
    for step in 1..=STEPS {
        let point = at(step as f32 / STEPS as f32);
        length += ((point.x - previous.x).powi(2) + (point.y - previous.y).powi(2)).sqrt();
        previous = point;
    }
    length
}

fn quad(a: Point, b: Point, c: Point, t: f32) -> Point {
    let u = 1. - t;
    Point::from_xy(
        u * u * a.x + 2. * u * t * b.x + t * t * c.x,
        u * u * a.y + 2. * u * t * b.y + t * t * c.y,
    )
}

fn cubic(a: Point, b: Point, c: Point, d: Point, t: f32) -> Point {
    let u = 1. - t;
    let (w0, w1, w2, w3) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
    Point::from_xy(
        w0 * a.x + w1 * b.x + w2 * c.x + w3 * d.x,
        w0 * a.y + w1 * b.y + w2 * c.y + w3 * d.y,
    )
}

/// Appends every geometry item, including nested groups with their transforms.
fn collect_paths(items: &[Shape], parent: Transform, frame: f32, out: &mut PathBuilder) {
    for item in items {
        match item {
            Shape::Group { items, hidden } if !*hidden => {
                let matrix = items
                    .iter()
                    .find_map(|item| match item {
                        Shape::Transform(transform) => {
                            Some(parent.pre_concat(transform.matrix(frame)))
                        }
                        _ => None,
                    })
                    .unwrap_or(parent);
                collect_paths(items, matrix, frame, out);
            }
            Shape::Path(path) => {
                if let Some(path) = path
                    .at(frame)
                    .to_path()
                    .and_then(|path| path.transform(parent))
                {
                    out.push_path(&path);
                }
            }
            Shape::Rect {
                position,
                size,
                roundness,
            } => {
                let center = position.values(frame);
                let size = size.values(frame);
                let (w, h) = (
                    size.first().copied().unwrap_or(0.),
                    size.get(1).copied().unwrap_or(0.),
                );
                let (x, y) = (
                    center.first().copied().unwrap_or(0.) - w / 2.,
                    center.get(1).copied().unwrap_or(0.) - h / 2.,
                );
                let radius = roundness.at(frame).min(w / 2.).min(h / 2.).max(0.);
                if let Some(path) =
                    rounded_rect(x, y, w, h, radius).and_then(|p| p.transform(parent))
                {
                    out.push_path(&path);
                }
            }
            Shape::Ellipse { position, size } => {
                let center = position.values(frame);
                let size = size.values(frame);
                let (w, h) = (
                    size.first().copied().unwrap_or(0.),
                    size.get(1).copied().unwrap_or(0.),
                );
                if let Some(path) = Rect::from_xywh(
                    center.first().copied().unwrap_or(0.) - w / 2.,
                    center.get(1).copied().unwrap_or(0.) - h / 2.,
                    w,
                    h,
                )
                .and_then(PathBuilder::from_oval)
                .and_then(|path| path.transform(parent))
                {
                    out.push_path(&path);
                }
            }
            _ => {}
        }
    }
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    if r <= 0. {
        return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    const K: f32 = 0.552_284_8;
    let c = r * K;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + c, y, x + w, y + r - c, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + c, x + w - r + c, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - c, y + h, x, y + h - r + c, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - c, x + r - c, y, x + r, y);
    pb.close();
    pb.finish()
}

fn with_opacity(color: Color, opacity: f32) -> Color {
    let mut color = color;
    color.set_alpha((color.alpha() * opacity).clamp(0., 1.));
    color
}

fn color_at(prop: &Prop, frame: f32) -> Color {
    let value = prop.values(frame);
    let channel = |index: usize| value.get(index).copied().unwrap_or(0.).clamp(0., 1.);
    Color::from_rgba(
        channel(0),
        channel(1),
        channel(2),
        value.get(3).copied().unwrap_or(1.).clamp(0., 1.),
    )
    .unwrap_or(Color::BLACK)
}

// ---------------------------------------------------------------------------
// Model

struct Layer {
    index: Option<i64>,
    parent: Option<i64>,
    hidden: bool,
    in_point: f32,
    out_point: f32,
    start_time: f32,
    stretch: f32,
    transform: LayerTransform,
    content: LayerContent,
    masks: Vec<MaskEntry>,
    is_matte_source: bool,
    /// `tt`: 1 alpha matte, 2 inverted alpha matte.
    matte: Option<u8>,
}

enum LayerContent {
    Shapes(Vec<Shape>),
    Solid {
        color: Color,
        width: f32,
        height: f32,
    },
    Precomp(String),
    Null,
}

#[derive(PartialEq, Eq)]
enum MaskMode {
    Add,
    Subtract,
    Intersect,
    None,
}

struct MaskEntry {
    mode: MaskMode,
    inverted: bool,
    path: PathProp,
    opacity: Prop,
}

struct LayerTransform {
    anchor: Prop,
    position: Prop,
    position_x: Option<Prop>,
    position_y: Option<Prop>,
    scale: Prop,
    rotation: Prop,
    opacity: Prop,
}

impl LayerTransform {
    fn parse(value: Option<&Value>) -> Self {
        let get = |key: &str, default: &[f32]| {
            value
                .and_then(|v| v.get(key))
                .map(Prop::parse)
                .unwrap_or_else(|| Prop::Static(default.to_vec()))
        };
        let split = value
            .and_then(|v| v.get("p"))
            .and_then(|p| p.get("s"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let position = value.and_then(|v| v.get("p"));
        Self {
            anchor: get("a", &[0., 0.]),
            position: get("p", &[0., 0.]),
            position_x: split
                .then(|| position.and_then(|p| p.get("x")).map(Prop::parse))
                .flatten(),
            position_y: split
                .then(|| position.and_then(|p| p.get("y")).map(Prop::parse))
                .flatten(),
            scale: get("s", &[100., 100.]),
            rotation: value
                .and_then(|v| v.get("r").or_else(|| v.get("rz")))
                .map(Prop::parse)
                .unwrap_or(Prop::Static(vec![0.])),
            opacity: get("o", &[100.]),
        }
    }

    /// `T(position) * R(rotation) * S(scale) * T(-anchor)`.
    fn matrix(&self, frame: f32) -> Transform {
        let anchor = self.anchor.values(frame);
        let (px, py) = match (&self.position_x, &self.position_y) {
            (Some(x), Some(y)) => (x.at(frame), y.at(frame)),
            _ => {
                let p = self.position.values(frame);
                (
                    p.first().copied().unwrap_or(0.),
                    p.get(1).copied().unwrap_or(0.),
                )
            }
        };
        let scale = self.scale.values(frame);
        let rotation = self.rotation.at(frame);
        Transform::from_translate(px, py)
            .pre_rotate(rotation)
            .pre_scale(
                scale.first().copied().unwrap_or(100.) / 100.,
                scale.get(1).copied().unwrap_or(100.) / 100.,
            )
            .pre_translate(
                -anchor.first().copied().unwrap_or(0.),
                -anchor.get(1).copied().unwrap_or(0.),
            )
    }
}

enum Shape {
    Group {
        items: Vec<Shape>,
        hidden: bool,
    },
    Path(PathProp),
    Rect {
        position: Prop,
        size: Prop,
        roundness: Prop,
    },
    Ellipse {
        position: Prop,
        size: Prop,
    },
    Fill {
        color: Prop,
        opacity: Prop,
        rule: FillRule,
    },
    GradientFill(Gradient),
    Stroke(StrokeStyle),
    Transform(LayerTransform),
    Trim {
        start: Prop,
        end: Prop,
        offset: Prop,
    },
    Unsupported,
}

struct StrokeStyle {
    color: Prop,
    gradient: Option<Gradient>,
    opacity: Prop,
    width: Prop,
    cap: LineCap,
    join: LineJoin,
    miter_limit: f32,
}

struct Gradient {
    linear: bool,
    start: Prop,
    end: Prop,
    stops: usize,
    colors: Prop,
    opacity: Prop,
    rule: FillRule,
}

impl Gradient {
    fn parse(value: &Value) -> Self {
        let g = value.get("g");
        Self {
            linear: value.get("t").and_then(Value::as_i64).unwrap_or(1) == 1,
            start: prop(value, "s", &[0., 0.]),
            end: prop(value, "e", &[0., 0.]),
            stops: g
                .and_then(|g| g.get("p"))
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
            colors: g
                .and_then(|g| g.get("k"))
                .map(Prop::parse)
                .unwrap_or(Prop::Static(Vec::new())),
            opacity: prop(value, "o", &[100.]),
            rule: fill_rule(value),
        }
    }

    fn shader(&self, frame: f32, opacity: f32) -> Option<Shader<'static>> {
        let raw = self.colors.values(frame);
        let count = self.stops.min(raw.len() / 4);
        if count == 0 {
            return None;
        }
        let alphas = &raw[count * 4..];
        let alpha_at = |offset: f32| -> f32 {
            let pairs: Vec<(f32, f32)> = alphas
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| (p[0], p[1]))
                .collect();
            match pairs.iter().position(|(o, _)| *o >= offset) {
                None => pairs.last().map_or(1., |(_, a)| *a),
                Some(0) => pairs[0].1,
                Some(i) => {
                    let (o0, a0) = pairs[i - 1];
                    let (o1, a1) = pairs[i];
                    let t = if o1 > o0 {
                        (offset - o0) / (o1 - o0)
                    } else {
                        0.
                    };
                    a0 + (a1 - a0) * t
                }
            }
        };
        let alpha = opacity * self.opacity.at(frame) / 100.;
        let stops = (0..count)
            .map(|i| {
                let c = &raw[i * 4..i * 4 + 4];
                let color = Color::from_rgba(
                    c[1].clamp(0., 1.),
                    c[2].clamp(0., 1.),
                    c[3].clamp(0., 1.),
                    (alpha_at(c[0]) * alpha).clamp(0., 1.),
                )
                .unwrap_or(Color::BLACK);
                GradientStop::new(c[0].clamp(0., 1.), color)
            })
            .collect::<Vec<_>>();
        let start = self.start.values(frame);
        let end = self.end.values(frame);
        let start = Point::from_xy(
            start.first().copied().unwrap_or(0.),
            start.get(1).copied().unwrap_or(0.),
        );
        let end = Point::from_xy(
            end.first().copied().unwrap_or(0.),
            end.get(1).copied().unwrap_or(0.),
        );
        if self.linear {
            LinearGradient::new(start, end, stops, SpreadMode::Pad, Transform::identity())
        } else {
            let radius = ((end.x - start.x).powi(2) + (end.y - start.y).powi(2)).sqrt();
            RadialGradient::new(
                start,
                0.,
                start,
                radius.max(0.01),
                stops,
                SpreadMode::Pad,
                Transform::identity(),
            )
        }
    }
}

fn num(value: &Value, key: &str) -> Option<f32> {
    value.get(key)?.as_f64().map(|v| v as f32)
}

fn prop(value: &Value, key: &str, default: &[f32]) -> Prop {
    value
        .get(key)
        .map(Prop::parse)
        .unwrap_or_else(|| Prop::Static(default.to_vec()))
}

fn fill_rule(value: &Value) -> FillRule {
    if value.get("r").and_then(Value::as_i64) == Some(2) {
        FillRule::EvenOdd
    } else {
        FillRule::Winding
    }
}

fn parse_layers(value: &Value) -> Vec<Layer> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(parse_layer)
        .collect()
}

fn parse_layer(value: &Value) -> Option<Layer> {
    let kind = value.get("ty")?.as_i64()?;
    let content = match kind {
        4 => LayerContent::Shapes(parse_shapes(value.get("shapes"))),
        3 => LayerContent::Null,
        0 => LayerContent::Precomp(value.get("refId")?.as_str()?.to_owned()),
        1 => LayerContent::Solid {
            color: parse_hex_color(value.get("sc").and_then(Value::as_str).unwrap_or("#000000")),
            width: num(value, "sw").unwrap_or(0.),
            height: num(value, "sh").unwrap_or(0.),
        },
        _ => return None,
    };
    let masks = value
        .get("masksProperties")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|mask| {
            Some(MaskEntry {
                mode: match mask.get("mode").and_then(Value::as_str).unwrap_or("a") {
                    "a" => MaskMode::Add,
                    "s" => MaskMode::Subtract,
                    "i" => MaskMode::Intersect,
                    _ => MaskMode::None,
                },
                inverted: mask.get("inv").and_then(Value::as_bool).unwrap_or(false),
                path: PathProp::parse(mask.get("pt")?),
                opacity: prop(mask, "o", &[100.]),
            })
        })
        .collect();
    Some(Layer {
        index: value.get("ind").and_then(Value::as_i64),
        parent: value.get("parent").and_then(Value::as_i64),
        hidden: value.get("hd").and_then(Value::as_bool).unwrap_or(false),
        in_point: num(value, "ip").unwrap_or(0.),
        out_point: num(value, "op").unwrap_or(f32::MAX),
        start_time: num(value, "st").unwrap_or(0.),
        stretch: num(value, "sr").filter(|sr| *sr > 0.).unwrap_or(1.),
        transform: LayerTransform::parse(value.get("ks")),
        content,
        masks,
        is_matte_source: value.get("td").and_then(Value::as_i64).unwrap_or(0) != 0,
        matte: value
            .get("tt")
            .and_then(Value::as_i64)
            .filter(|tt| matches!(tt, 1 | 2))
            .map(|tt| tt as u8),
    })
}

fn parse_hex_color(hex: &str) -> Color {
    let hex = hex.trim_start_matches('#');
    let channel = |i: usize| u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    Color::from_rgba8(channel(0), channel(2), channel(4), 255)
}

fn parse_shapes(value: Option<&Value>) -> Vec<Shape> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(parse_shape)
        .collect()
}

fn parse_shape(value: &Value) -> Shape {
    let hidden = value.get("hd").and_then(Value::as_bool).unwrap_or(false);
    match value.get("ty").and_then(Value::as_str).unwrap_or("") {
        "gr" => Shape::Group {
            items: parse_shapes(value.get("it")),
            hidden,
        },
        _ if hidden => Shape::Unsupported,
        "sh" => value
            .get("ks")
            .map(|ks| Shape::Path(PathProp::parse(ks)))
            .unwrap_or(Shape::Unsupported),
        "rc" => Shape::Rect {
            position: prop(value, "p", &[0., 0.]),
            size: prop(value, "s", &[0., 0.]),
            roundness: prop(value, "r", &[0.]),
        },
        "el" => Shape::Ellipse {
            position: prop(value, "p", &[0., 0.]),
            size: prop(value, "s", &[0., 0.]),
        },
        "fl" => Shape::Fill {
            color: prop(value, "c", &[0., 0., 0., 1.]),
            opacity: prop(value, "o", &[100.]),
            rule: fill_rule(value),
        },
        "gf" => Shape::GradientFill(Gradient::parse(value)),
        kind @ ("st" | "gs") => Shape::Stroke(StrokeStyle {
            color: prop(value, "c", &[0., 0., 0., 1.]),
            gradient: (kind == "gs").then(|| Gradient::parse(value)),
            opacity: prop(value, "o", &[100.]),
            width: prop(value, "w", &[1.]),
            cap: match value.get("lc").and_then(Value::as_i64) {
                Some(2) => LineCap::Round,
                Some(3) => LineCap::Square,
                _ => LineCap::Butt,
            },
            join: match value.get("lj").and_then(Value::as_i64) {
                Some(2) => LineJoin::Round,
                Some(3) => LineJoin::Bevel,
                _ => LineJoin::Miter,
            },
            miter_limit: num(value, "ml").unwrap_or(4.),
        }),
        "tr" => Shape::Transform(LayerTransform::parse(Some(value))),
        "tm" => Shape::Trim {
            start: prop(value, "s", &[0.]),
            end: prop(value, "e", &[100.]),
            offset: prop(value, "o", &[0.]),
        },
        _ => Shape::Unsupported,
    }
}

// ---------------------------------------------------------------------------
// Animated properties

struct Keyframe<T> {
    time: f32,
    start: T,
    end: Option<T>,
    hold: bool,
    out_x: f32,
    out_y: f32,
    in_x: f32,
    in_y: f32,
    /// Spatial tangents of position keyframes.
    out_tangent: Option<[f32; 2]>,
    in_tangent: Option<[f32; 2]>,
}

enum Prop {
    Static(Vec<f32>),
    Animated(Vec<Keyframe<Vec<f32>>>),
}

fn floats(value: &Value) -> Vec<f32> {
    match value {
        Value::Number(n) => vec![n.as_f64().unwrap_or(0.) as f32],
        Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_f64().map(|v| v as f32))
            .collect(),
        _ => Vec::new(),
    }
}

fn first_float(value: Option<&Value>, default: f32) -> f32 {
    match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(default as f64) as f32,
        Some(Value::Array(items)) => items
            .first()
            .and_then(Value::as_f64)
            .unwrap_or(default as f64) as f32,
        _ => default,
    }
}

fn is_keyframes(k: &Value) -> bool {
    k.as_array()
        .and_then(|items| items.first())
        .is_some_and(|first| first.get("t").is_some())
}

fn parse_keyframes<T>(k: &Value, parse: impl Fn(&Value) -> Option<T>) -> Vec<Keyframe<T>> {
    k.as_array()
        .into_iter()
        .flatten()
        .filter_map(|kf| {
            let start = kf.get("s").and_then(&parse);
            let end = kf.get("e").and_then(&parse);
            let tangent = |key: &str| {
                let values = kf.get(key).map(floats)?;
                (values.len() >= 2).then(|| [values[0], values[1]])
            };
            Some(Keyframe {
                time: kf.get("t")?.as_f64()? as f32,
                start: start?,
                end,
                hold: kf.get("h").and_then(Value::as_i64).unwrap_or(0) == 1,
                out_x: first_float(kf.get("o").and_then(|o| o.get("x")), 0.),
                out_y: first_float(kf.get("o").and_then(|o| o.get("y")), 0.),
                in_x: first_float(kf.get("i").and_then(|i| i.get("x")), 1.),
                in_y: first_float(kf.get("i").and_then(|i| i.get("y")), 1.),
                out_tangent: tangent("to"),
                in_tangent: tangent("ti"),
            })
        })
        .collect()
}

/// Cubic bezier easing `(0,0) (x1,y1) (x2,y2) (1,1)` evaluated at `x`.
fn ease(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    if (x1 - y1).abs() < 1e-4 && (x2 - y2).abs() < 1e-4 {
        return x;
    }
    let bezier = |a: f32, b: f32, t: f32| {
        let u = 1. - t;
        3. * u * u * t * a + 3. * u * t * t * b + t * t * t
    };
    let (mut lo, mut hi) = (0f32, 1f32);
    let mut t = x;
    for _ in 0..24 {
        let value = bezier(x1, x2, t);
        if (value - x).abs() < 1e-4 {
            break;
        }
        if value < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.;
    }
    bezier(y1, y2, t)
}

/// The keyframe pair around `frame`: `(from, to, eased progress)`.
fn segment<T>(keyframes: &[Keyframe<T>], frame: f32) -> (usize, Option<usize>, f32) {
    let last = keyframes.len() - 1;
    if frame <= keyframes[0].time {
        return (0, None, 0.);
    }
    let index = keyframes
        .iter()
        .rposition(|kf| kf.time <= frame)
        .unwrap_or(0);
    if index >= last {
        return (last, None, 0.);
    }
    let from = &keyframes[index];
    let to = &keyframes[index + 1];
    if from.hold || to.time <= from.time {
        return (index, None, 0.);
    }
    let progress = (frame - from.time) / (to.time - from.time);
    (
        index,
        Some(index + 1),
        ease(
            from.out_x,
            from.out_y,
            from.in_x,
            from.in_y,
            progress.clamp(0., 1.),
        ),
    )
}

impl Prop {
    fn parse(value: &Value) -> Self {
        let k = value.get("k").unwrap_or(value);
        if is_keyframes(k) {
            let keyframes = parse_keyframes(k, |v| Some(floats(v)));
            if !keyframes.is_empty() {
                return Self::Animated(keyframes);
            }
        }
        Self::Static(floats(k))
    }

    fn values(&self, frame: f32) -> Vec<f32> {
        match self {
            Self::Static(values) => values.clone(),
            Self::Animated(keyframes) => {
                let (from, to, t) = segment(keyframes, frame);
                let start = &keyframes[from].start;
                let Some(to) = to else {
                    // Past the last keyframe, legacy files keep the value in `e`.
                    return if from > 0
                        && frame > keyframes[from].time
                        && keyframes[from].start.is_empty()
                    {
                        keyframes[from - 1].end.clone().unwrap_or_default()
                    } else {
                        start.clone()
                    };
                };
                let end = keyframes[from].end.as_ref().unwrap_or(&keyframes[to].start);
                if let (Some(out_t), Some(in_t)) =
                    (keyframes[from].out_tangent, keyframes[from].in_tangent)
                    && start.len() >= 2
                    && end.len() >= 2
                    && (out_t != [0., 0.] || in_t != [0., 0.])
                {
                    let p0 = Point::from_xy(start[0], start[1]);
                    let p3 = Point::from_xy(end[0], end[1]);
                    let p1 = Point::from_xy(p0.x + out_t[0], p0.y + out_t[1]);
                    let p2 = Point::from_xy(p3.x + in_t[0], p3.y + in_t[1]);
                    let point = cubic(p0, p1, p2, p3, t);
                    let mut result = vec![point.x, point.y];
                    result.extend(start.iter().zip(end).skip(2).map(|(a, b)| a + (b - a) * t));
                    return result;
                }
                start
                    .iter()
                    .zip(end)
                    .map(|(a, b)| a + (b - a) * t)
                    .collect()
            }
        }
    }

    fn at(&self, frame: f32) -> f32 {
        self.values(frame).first().copied().unwrap_or(0.)
    }
}

#[derive(Clone, Default)]
struct PathData {
    closed: bool,
    vertices: Vec<[f32; 2]>,
    in_tangents: Vec<[f32; 2]>,
    out_tangents: Vec<[f32; 2]>,
}

impl PathData {
    fn parse(value: &Value) -> Option<Self> {
        let value = match value {
            Value::Array(items) => items.first()?,
            other => other,
        };
        let points = |key: &str| -> Vec<[f32; 2]> {
            value
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|p| {
                    let p = floats(p);
                    [
                        p.first().copied().unwrap_or(0.),
                        p.get(1).copied().unwrap_or(0.),
                    ]
                })
                .collect()
        };
        Some(Self {
            closed: value.get("c").and_then(Value::as_bool).unwrap_or(false),
            vertices: points("v"),
            in_tangents: points("i"),
            out_tangents: points("o"),
        })
    }

    fn lerp(&self, other: &Self, t: f32) -> Self {
        let mix = |a: &[[f32; 2]], b: &[[f32; 2]]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t])
                .collect()
        };
        if self.vertices.len() != other.vertices.len() {
            return if t < 1. { self.clone() } else { other.clone() };
        }
        Self {
            closed: self.closed,
            vertices: mix(&self.vertices, &other.vertices),
            in_tangents: mix(&self.in_tangents, &other.in_tangents),
            out_tangents: mix(&self.out_tangents, &other.out_tangents),
        }
    }

    fn to_path(&self) -> Option<Path> {
        let count = self.vertices.len();
        if count == 0 {
            return None;
        }
        let tangent = |list: &[[f32; 2]], i: usize| list.get(i).copied().unwrap_or([0., 0.]);
        let mut pb = PathBuilder::new();
        pb.move_to(self.vertices[0][0], self.vertices[0][1]);
        let segments = if self.closed { count } else { count - 1 };
        for i in 0..segments {
            let from = self.vertices[i];
            let to = self.vertices[(i + 1) % count];
            let out = tangent(&self.out_tangents, i);
            let inn = tangent(&self.in_tangents, (i + 1) % count);
            pb.cubic_to(
                from[0] + out[0],
                from[1] + out[1],
                to[0] + inn[0],
                to[1] + inn[1],
                to[0],
                to[1],
            );
        }
        if self.closed {
            pb.close();
        }
        pb.finish()
    }
}

enum PathProp {
    Static(PathData),
    Animated(Vec<Keyframe<PathData>>),
}

impl PathProp {
    fn parse(value: &Value) -> Self {
        let k = value.get("k").unwrap_or(value);
        if is_keyframes(k) {
            let keyframes = parse_keyframes(k, PathData::parse);
            if !keyframes.is_empty() {
                return Self::Animated(keyframes);
            }
        }
        Self::Static(PathData::parse(k).unwrap_or_default())
    }

    fn at(&self, frame: f32) -> PathData {
        match self {
            Self::Static(path) => path.clone(),
            Self::Animated(keyframes) => {
                let (from, to, t) = segment(keyframes, frame);
                match to {
                    Some(to) => {
                        let end = keyframes[from].end.as_ref().unwrap_or(&keyframes[to].start);
                        keyframes[from].start.lerp(end, t)
                    }
                    None => keyframes[from].start.clone(),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Animation;

    const SAMPLE: &str = r#"{"v":"5.5.2","fr":60,"ip":0,"op":60,"w":512,"h":512,
        "layers":[{"ddd":0,"ind":1,"ty":4,"ks":{"o":{"a":0,"k":100},"r":{"a":0,"k":0},
        "p":{"a":0,"k":[256,256,0]},"a":{"a":0,"k":[0,0,0]},"s":{"a":0,"k":[100,100,100]}},
        "shapes":[{"ty":"gr","it":[{"ty":"el","p":{"a":0,"k":[0,0]},
        "s":{"a":1,"k":[{"t":0,"s":[100,100],"i":{"x":[0.5],"y":[1]},"o":{"x":[0.5],"y":[0]}},
        {"t":60,"s":[400,400]}]}},
        {"ty":"fl","c":{"a":0,"k":[1,0,0,1]},"o":{"a":0,"k":100}},
        {"ty":"tr","p":{"a":0,"k":[0,0]},"a":{"a":0,"k":[0,0]},"s":{"a":0,"k":[100,100]},
        "r":{"a":0,"k":0},"o":{"a":0,"k":100}}]}],"ip":0,"op":60,"st":0}]}"#;

    #[test]
    fn renders_an_animated_ellipse_growing_over_time() {
        let animation = Animation::from_bytes(SAMPLE.as_bytes()).expect("parse");
        assert_eq!(animation.frame_count(), 60);
        let alpha_at = |frame: usize, x: u32| {
            let pixmap = animation.render(frame, 64, 64).expect("render");
            pixmap.pixel(x, 32).map_or(0, |p| p.alpha())
        };
        // The 100 px circle covers the center but not x = 32 + 16 at frame 0.
        assert_eq!(alpha_at(0, 32), 255);
        assert_eq!(alpha_at(0, 52), 0);
        // By the last frame it reaches 400 / 512 of the canvas.
        assert_eq!(alpha_at(59, 52), 255);
    }

    #[test]
    fn rejects_non_lottie_payloads() {
        assert!(Animation::from_bytes(b"not json").is_none());
        assert!(Animation::from_bytes(br#"{"w":0,"h":0}"#).is_none());
    }
}

#[cfg(test)]
mod upstream_samples {
    use super::Animation;

    /// Renders Telegram Desktop's bundled `.tgs` animations when the sibling checkout
    /// exists; set `PG_LOTTIE_DUMP` to a folder to write contact sheets for review.
    #[test]
    fn renders_bundled_telegram_animations() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../tdesktop-original/Telegram/Resources/animations");
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return;
        };
        let dump = std::env::var_os("PG_LOTTIE_DUMP").map(std::path::PathBuf::from);
        let mut rendered = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("tgs") {
                continue;
            }
            let bytes = std::fs::read(&path).expect("read");
            let animation = Animation::from_bytes(&bytes).expect("parse bundled animation");
            let count = animation.frame_count();
            let frames: Vec<_> = (0..4)
                .map(|i| animation.render(i * count / 4, 128, 128).expect("render"))
                .collect();
            assert!(
                frames
                    .iter()
                    .any(|f| f.pixels().iter().any(|p| p.alpha() > 0))
            );
            rendered += 1;
            if let Some(dump) = &dump {
                let mut sheet =
                    image::RgbaImage::from_pixel(512, 128, image::Rgba([255, 255, 255, 255]));
                for (i, frame) in frames.into_iter().enumerate() {
                    let data = frame.clone().take_demultiplied();
                    let tile = image::RgbaImage::from_raw(128, 128, data).expect("tile");
                    image::imageops::overlay(&mut sheet, &tile, (i * 128) as i64, 0);
                }
                let name = path.file_stem().unwrap().to_string_lossy().to_string();
                sheet.save(dump.join(format!("{name}.png"))).expect("save");
            }
        }
        assert!(rendered > 0);
    }
}
