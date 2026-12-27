use pyo3::{exceptions::PyValueError, prelude::*, types::PyBytes};
use skia_safe::path::AddPathMode;
use skia_safe::{
    AlphaType, BlendMode, Color, Color4f, ColorType, Data, FilterMode, Font, FontMgr, Image,
    ImageInfo, Matrix, Paint, PathBuilder, PathFillType, PathVerb, Point, Rect, SamplingOptions,
    Surface, TileMode, canvas::SrcRectConstraint, gradient, images, jpeg_encoder, paint,
    png_encoder, MaskFilter, surfaces, webp_encoder,
};
use skia_safe::{ConditionallySend, Sendable};
use std::{collections::HashMap, sync::Mutex};

type Rgba = (u8, u8, u8, u8);
type Bounds = (f32, f32, f32, f32);
type Transform = (f32, f32, f32, f32, f32, f32);
type Gradient = (Vec<f32>, Vec<(f32, Rgba)>, Transform);
type Stroke = (String, String, Vec<f32>, f32, f32, f32);
type Shadow = (Rgba, f32, f32, f32);
type Face = (String, u32);
type GlyphRun = (Face, Vec<u16>, Vec<(f32, f32)>, f32);

fn color((r, g, b, a): Rgba) -> Color {
    Color::from_argb(a, r, g, b)
}

fn rect((l, t, r, b): Bounds) -> Rect {
    Rect::new(l, t, r, b)
}

fn matrix((a, b, c, d, e, f): Transform) -> Matrix {
    Matrix::new_all(a, c, e, b, d, f, 0.0, 0.0, 1.0)
}

fn ttc_face(data: &[u8], index: u32) -> Option<Vec<u8>> {
    if data.len() < 12 || &data[..4] != b"ttcf" {
        return None;
    }
    let count = u32::from_be_bytes(data[8..12].try_into().ok()?);
    if index >= count {
        return None;
    }
    let entry = 12usize.checked_add(index as usize * 4)?;
    let face = u32::from_be_bytes(data.get(entry..entry + 4)?.try_into().ok()?) as usize;
    let header = data.get(face..face + 12)?;
    let tables = u16::from_be_bytes([header[4], header[5]]) as usize;
    let directory_end = face.checked_add(12 + tables * 16)?;
    if directory_end > data.len() {
        return None;
    }
    let mut out = vec![0u8; 12 + tables * 16];
    out[..12].copy_from_slice(&data[face..face + 12]);
    for i in 0..tables {
        let record = face + 12 + i * 16;
        let source = data.get(record..record + 16)?;
        let offset = u32::from_be_bytes(source[8..12].try_into().ok()?) as usize;
        let length = u32::from_be_bytes(source[12..16].try_into().ok()?) as usize;
        let table = data.get(offset..offset.checked_add(length)?)?;
        let target = out.len();
        let slot = 12 + i * 16;
        out[slot..slot + 16].copy_from_slice(source);
        out[slot + 8..slot + 12].copy_from_slice(&u32::try_from(target).ok()?.to_be_bytes());
        out.extend_from_slice(table);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    Some(out)
}

fn load_typeface(manager: &FontMgr, path: &str, index: u32) -> Option<skia_safe::Typeface> {
    let data = std::fs::read(path).ok()?;
    let face = ttc_face(&data, index);
    let (bytes, face_index) = match face {
        Some(ref face) => (face.as_slice(), 0),
        None => (data.as_slice(), index),
    };
    manager.new_from_data(Data::new_copy(bytes), face_index)
}

fn rgba_info(width: i32, height: i32) -> ImageInfo {
    ImageInfo::new(
        (width, height),
        ColorType::RGBA8888,
        AlphaType::Unpremul,
        None,
    )
}

fn invalid_size() -> PyErr {
    PyValueError::new_err("invalid raster dimensions or RGBA length")
}

fn row_bytes(width: i32, height: i32) -> PyResult<(usize, usize)> {
    let stride = usize::try_from(width).ok().and_then(|w| w.checked_mul(4));
    stride
        .and_then(|stride| {
            let length = stride.checked_mul(usize::try_from(height).ok()?)?;
            (length <= isize::MAX as usize).then_some((stride, length))
        })
        .ok_or_else(invalid_size)
}

fn make_surface(width: i32, height: i32) -> PyResult<Surface> {
    surfaces::raster_n32_premul((width, height)).ok_or_else(invalid_size)
}

fn blend_mode(mode: &str) -> BlendMode {
    match mode {
        "clear" => BlendMode::Clear,
        "copy" => BlendMode::Src,
        "source-in" => BlendMode::SrcIn,
        "source-out" => BlendMode::SrcOut,
        "source-atop" => BlendMode::SrcATop,
        "destination-over" => BlendMode::DstOver,
        "destination-in" => BlendMode::DstIn,
        "destination-out" => BlendMode::DstOut,
        "destination-atop" => BlendMode::DstATop,
        "xor" => BlendMode::Xor,
        "lighter" => BlendMode::Plus,
        "multiply" => BlendMode::Multiply,
        "screen" => BlendMode::Screen,
        "overlay" => BlendMode::Overlay,
        "darken" => BlendMode::Darken,
        "lighten" => BlendMode::Lighten,
        "color-dodge" => BlendMode::ColorDodge,
        "color-burn" => BlendMode::ColorBurn,
        "hard-light" => BlendMode::HardLight,
        "soft-light" => BlendMode::SoftLight,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => BlendMode::SrcOver,
    }
}

fn wrap_degrees(angle: f32) -> f32 {
    // Skia reduces an angle only when it is strictly inside (-360, 360).
    // ±360 becomes a zero sweep, so a full turn has to be split before this.
    let mut wrapped = angle % 360.0;
    if wrapped <= -360.0 || wrapped >= 360.0 {
        wrapped = 0.0;
    }
    wrapped
}

fn add_ellipse_arc(path: &mut PathBuilder, nums: &[f32]) {
    if nums.len() < 8 || !nums[..8].iter().all(|value| value.is_finite()) {
        return;
    }
    let (cx, cy, ux, uy, vx, vy, start, sweep) = (
        nums[0], nums[1], nums[2], nums[3], nums[4], nums[5], nums[6], nums[7],
    );
    let mut remaining = sweep.to_degrees();
    if remaining == 0.0 || remaining.abs() > 3600.0 {
        return;
    }
    let mut arc = PathBuilder::new();
    let mut angle = wrap_degrees(start.to_degrees());
    // Pieces stay at most 180°. A single ±360° sweep would collapse to nothing.
    while remaining.abs() > 1.0e-4 {
        let step = remaining.clamp(-180.0, 180.0);
        if step == 0.0 {
            break;
        }
        arc.arc_to(
            Rect::new(-1.0, -1.0, 1.0, 1.0),
            angle,
            step,
            arc.is_empty(),
        );
        angle = wrap_degrees(angle + step);
        remaining -= step;
    }
    if arc.is_empty() {
        return;
    }
    // Unit-circle (cos, sin) maps to center + u*cos + v*sin. Points are already
    // in device space, so this is the only transform applied to the arc.
    let matrix = Matrix::new_all(ux, vx, cx, uy, vy, cy, 0.0, 0.0, 1.0);
    path.add_path_with_transform(&arc.detach(), &matrix, AddPathMode::Extend);
}

const TWO_PI_F32: f32 = std::f32::consts::PI * 2.0;
const RAD_TO_DEG_F32: f32 = 180.0 / std::f32::consts::PI;

fn nearly_equal(first: f32, second: f32) -> bool {
    (first - second).abs() <= (1.0 / 4096.0) * first.abs().max(second.abs())
}

// CanvasPath::CanonicalizeAngle and AdjustEndAngle, all in float.
fn blink_arc_range(start_input: f32, end_input: f32, anticlockwise: bool) -> (f32, f32) {
    let mut start = start_input % TWO_PI_F32;
    if start < 0.0 {
        start += TWO_PI_F32;
        if start >= TWO_PI_F32 {
            start -= TWO_PI_F32;
        }
    }
    let mut end = end_input + (start - start_input);
    if !anticlockwise && end - start >= TWO_PI_F32 {
        end = start + TWO_PI_F32;
    } else if anticlockwise && start - end >= TWO_PI_F32 {
        end = start - TWO_PI_F32;
    } else if !anticlockwise && start > end {
        end = start + (TWO_PI_F32 - (start - end) % TWO_PI_F32);
    } else if anticlockwise && start < end {
        end = start - (TWO_PI_F32 - (end - start) % TWO_PI_F32);
    }
    (start, end)
}

fn blink_local_path(nums: &[f32]) -> Option<(skia_safe::Path, Transform)> {
    if nums.len() < 14 || !nums[..14].iter().all(|value| value.is_finite()) {
        return None;
    }
    let (x, y, rx, ry, rotation) = (nums[0], nums[1], nums[2], nums[3], nums[4]);
    let (start_input, end_input, anticlockwise) = (nums[5], nums[6], nums[7] != 0.0);
    let ctm = (nums[8], nums[9], nums[10], nums[11], nums[12], nums[13]);

    let (start, end) = blink_arc_range(start_input, end_input, anticlockwise);
    let mut local = PathBuilder::new();
    if start == end {
        let cos = start.cos();
        let sin = start.sin();
        let (point_x, point_y) = if rotation == 0.0 {
            (x + rx * cos, y + ry * sin)
        } else {
            let angle = rotation as f64;
            let (sin_r, cos_r) = (angle.sin() as f32, angle.cos() as f32);
            (x + cos_r * rx * cos - sin_r * ry * sin,
             y + sin_r * rx * cos + cos_r * ry * sin)
        };
        local.move_to((point_x, point_y));
        local.line_to((point_x, point_y));
        return Some((local.detach(), ctm));
    }
    let start_degrees = start * RAD_TO_DEG_F32;
    let sweep_degrees = (end - start) * RAD_TO_DEG_F32;
    let oval = if rotation == 0.0 {
        Rect::new(x - rx, y - ry, x + rx, y + ry)
    } else {
        Rect::new(-rx, -ry, rx, ry)
    };
    if nearly_equal(sweep_degrees.abs(), 360.0) {
        let sweep180 = 180.0_f32.copysign(sweep_degrees);
        local.arc_to(&oval, start_degrees, sweep180, false);
        local.arc_to(&oval, start_degrees + sweep180, sweep180, false);
    } else {
        local.arc_to(&oval, start_degrees, sweep_degrees, false);
    }
    if rotation != 0.0 {
        let angle = rotation as f64;
        let (sin, cos) = (angle.sin() as f32, angle.cos() as f32);
        local.transform(&matrix((cos, sin, -sin, cos, x, y)));
    }
    Some((local.detach(), ctm))
}

fn add_blink_ellipse(path: &mut PathBuilder, nums: &[f32]) {
    if let Some((local, ctm)) = blink_local_path(nums) {
        path.add_path_with_transform(&local, &matrix(ctm), AddPathMode::Extend);
    }
}

fn brush(rgba: Rgba, gradient: Option<Gradient>, blend: &str, stroke: Option<Stroke>) -> Paint {
    let mut paint = Paint::default();
    paint
        .set_color(color(rgba))
        .set_anti_alias(true)
        .set_blend_mode(blend_mode(blend));
    if let Some((coords, mut stops, transform)) = gradient {
        if stops.len() == 1 {
            stops.push((1.0, stops[0].1));
        }
        let (positions, colors): (Vec<_>, Vec<_>) = stops
            .into_iter()
            .map(|(offset, rgba)| (offset, Color4f::from(color(rgba))))
            .unzip();
        let transform = matrix(transform);
        let stops = gradient::Colors::new(&colors, Some(&positions), TileMode::Clamp, None);
        let spec = gradient::Gradient::new(
            stops,
            gradient::Interpolation {
                in_premul: gradient::interpolation::InPremul::Yes,
                ..Default::default()
            },
        );
        let shader = if colors.is_empty() {
            None
        } else {
            match coords.as_slice() {
                [x0, y0, x1, y1] if (x0, y0) != (x1, y1) => {
                    gradient::shaders::linear_gradient(((*x0, *y0), (*x1, *y1)), &spec, &transform)
                }
                [x0, y0, r0, x1, y1, r1] => gradient::shaders::two_point_conical_gradient(
                    ((*x0, *y0), *r0),
                    ((*x1, *y1), *r1),
                    &spec,
                    &transform,
                ),
                _ => None,
            }
        };
        if let Some(shader) = shader {
            paint.set_color(Color::WHITE).set_shader(shader).set_dither(true);
        } else {
            paint.set_color(Color::TRANSPARENT);
        }
    }
    if let Some((cap, join, dash, width, miter, dash_offset)) = stroke {
        paint
            .set_style(paint::Style::Stroke)
            .set_stroke_width(width)
            .set_stroke_miter(miter);
        paint.set_stroke_cap(match cap.as_str() {
            "round" => paint::Cap::Round,
            "square" => paint::Cap::Square,
            _ => paint::Cap::Butt,
        });
        paint.set_stroke_join(match join.as_str() {
            "round" => paint::Join::Round,
            "bevel" => paint::Join::Bevel,
            _ => paint::Join::Miter,
        });
        if !dash.is_empty() {
            paint.set_path_effect(skia_safe::dash_path_effect::new(&dash, dash_offset));
        }
    }
    paint
}

fn with_alpha(mut paint: Paint, alpha: f32) -> Paint {
    if alpha.is_finite() && (0.0..1.0).contains(&alpha) {
        paint.set_alpha((alpha.clamp(0.0, 1.0) * 255.0).round() as u8);
    }
    paint
}

const IDENTITY: Transform = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
const CONIC_TOLERANCE: f32 = 0.25;

#[derive(Clone, Copy)]
struct Conic {
    points: [(f32, f32); 3],
    weight: f32,
}

fn map_point((a, b, c, d, e, f): Transform, (x, y): (f32, f32)) -> (f32, f32) {
    (a * x + c * y + e, b * x + d * y + f)
}

fn axis_aligned((_, b, c, _, _, _): Transform) -> bool {
    b == 0.0 && c == 0.0
}

fn scale_point((x, y): (f32, f32), factor: f32) -> (f32, f32) {
    (x * factor, y * factor)
}

fn add_points((ax, ay): (f32, f32), (bx, by): (f32, f32)) -> (f32, f32) {
    (ax + bx, ay + by)
}

// SkConic::computeQuadPOW2 with the edge builder's 0.25 tolerance, measured on
// the device-space conic because that is where Skia decides the subdivision.
fn conic_quad_level(conic: Conic, transform: Transform) -> u32 {
    let [p0, p1, p2] = conic.points.map(|point| map_point(transform, point));
    let a = conic.weight - 1.0;
    let k = a / (4.0 * (2.0 + a));
    let x = k * (p0.0 - 2.0 * p1.0 + p2.0);
    let y = k * (p0.1 - 2.0 * p1.1 + p2.1);
    let mut error = (x * x + y * y).sqrt();
    let mut level = 0;
    while level < 5 && !(error <= CONIC_TOLERANCE) {
        error *= 0.25;
        level += 1;
    }
    level
}

// SkConic::chop (non-legacy formula) in single precision.
fn chop_conic(conic: Conic) -> (Conic, Conic) {
    let scale = 1.0 / (1.0 + conic.weight);
    let t0 = scale_point(conic.points[0], scale);
    let t1 = scale_point(conic.points[1], conic.weight * scale);
    let t2 = scale_point(conic.points[2], scale);
    let middle = add_points(add_points(scale_point(t0, 0.5), t1), scale_point(t2, 0.5));
    let weight = (0.5 + conic.weight * 0.5).sqrt();
    (
        Conic { points: [conic.points[0], add_points(t0, t1), middle], weight },
        Conic { points: [middle, add_points(t1, t2), conic.points[2]], weight },
    )
}

fn between(first: f32, middle: f32, last: f32) -> bool {
    (first - middle) * (last - middle) <= 0.0
}

// SkConic::subdivide: emit (control, end) pairs for each quadratic, keeping
// monotonic conics y-ordered so the scan converter cannot hang.
fn subdivide_conic(conic: Conic, level: u32, quads: &mut Vec<((f32, f32), (f32, f32))>) {
    if level == 0 {
        quads.push((conic.points[1], conic.points[2]));
        return;
    }
    let (mut first, mut second) = chop_conic(conic);
    let start_y = conic.points[0].1;
    let end_y = conic.points[2].1;
    if between(start_y, conic.points[1].1, end_y) {
        let middle_y = first.points[2].1;
        if !between(start_y, middle_y, end_y) {
            let closer = if (middle_y - start_y).abs() < (middle_y - end_y).abs() {
                start_y
            } else {
                end_y
            };
            first.points[2].1 = closer;
            second.points[0].1 = closer;
        }
        if !between(start_y, first.points[1].1, first.points[2].1) {
            first.points[1].1 = start_y;
        }
        if !between(second.points[0].1, second.points[1].1, end_y) {
            second.points[1].1 = end_y;
        }
    }
    subdivide_conic(first, level - 1, quads);
    subdivide_conic(second, level - 1, quads);
}

// Chrome rasterizes conics by chopping them in path space and mapping the
// resulting quadratics through the transform. Skia's prebuilt conic path
// rounds those quads differently, changing antialiasing coverage; reproduce
// Chrome's quads here so canvas fingerprints match.
#[derive(Clone, Copy)]
struct AppendCursor {
    empty: bool,
    closed: bool,
    current: (f32, f32),
    contour_start: (f32, f32),
}

impl AppendCursor {
    fn new() -> Self {
        Self {
            empty: true,
            closed: false,
            current: (0.0, 0.0),
            contour_start: (0.0, 0.0),
        }
    }
}

fn points_nearly_equal(first: (f32, f32), second: (f32, f32)) -> bool {
    // SkScalarNearlyEqual's default tolerance is SK_ScalarNearlyZero = 1/4096.
    const TOLERANCE: f32 = 1.0 / 4096.0;
    (first.0 - second.0).abs() <= TOLERANCE && (first.1 - second.1).abs() <= TOLERANCE
}

fn append_mapped_path(path: &mut PathBuilder, local: &skia_safe::Path, transform: Transform) {
    let mut cursor = AppendCursor::new();
    append_mapped_path_with_cursor(path, local, transform, &mut cursor, false);
}

fn append_mapped_path_with_cursor(
    path: &mut PathBuilder,
    local: &skia_safe::Path,
    transform: Transform,
    cursor: &mut AppendCursor,
    keep_conics: bool,
) {
    let points = local.points();
    let weights = local.conic_weights();
    let mut point_index = 0;
    let mut weight_index = 0;
    let mut contour_start = (0.0, 0.0);
    let mut current = contour_start;
    let mut first_verb = true;
    for verb in local.verbs() {
        match *verb {
            PathVerb::Move => {
                current = (points[point_index].x, points[point_index].y);
                point_index += 1;
                contour_start = current;
                let mapped = map_point(transform, current);
                if first_verb && !cursor.empty {
                    // Blink adds an ellipse with SkPathBuilder::arcTo(...,
                    // forceMoveTo=false) on the shared path: closed contours
                    // first get a moveTo back to their start, and a line is
                    // added only when the arc start differs from the last point.
                    if cursor.closed {
                        let add_line = !points_nearly_equal(cursor.current, mapped);
                        let start = cursor.contour_start;
                        path.move_to(start);
                        if add_line {
                            path.line_to(mapped);
                            cursor.current = mapped;
                        } else {
                            cursor.current = start;
                        }
                        cursor.contour_start = start;
                        cursor.closed = false;
                    } else if !points_nearly_equal(cursor.current, mapped) {
                        path.line_to(mapped);
                        cursor.current = mapped;
                    }
                } else {
                    path.move_to(mapped);
                    cursor.empty = false;
                    cursor.closed = false;
                    cursor.current = mapped;
                    cursor.contour_start = mapped;
                }
            }
            PathVerb::Line => {
                current = (points[point_index].x, points[point_index].y);
                point_index += 1;
                let mapped = map_point(transform, current);
                path.line_to(mapped);
                cursor.empty = false;
                cursor.closed = false;
                cursor.current = mapped;
            }
            PathVerb::Quad => {
                let control = (points[point_index].x, points[point_index].y);
                let end = (points[point_index + 1].x, points[point_index + 1].y);
                point_index += 2;
                path.quad_to(map_point(transform, control), map_point(transform, end));
                current = end;
                cursor.empty = false;
                cursor.closed = false;
                cursor.current = map_point(transform, end);
            }
            PathVerb::Conic => {
                let control = (points[point_index].x, points[point_index].y);
                let end = (points[point_index + 1].x, points[point_index + 1].y);
                point_index += 2;
                let conic = Conic {
                    points: [current, control, end],
                    weight: weights[weight_index],
                };
                weight_index += 1;
                if keep_conics {
                    path.conic_to(
                        map_point(transform, control),
                        map_point(transform, end),
                        conic.weight,
                    );
                } else {
                    let level = conic_quad_level(conic, transform);
                    let mut quads = Vec::with_capacity(1usize << level);
                    subdivide_conic(conic, level, &mut quads);
                    for (quad_control, quad_end) in quads {
                        path.quad_to(
                            map_point(transform, quad_control),
                            map_point(transform, quad_end),
                        );
                    }
                }
                current = end;
                cursor.empty = false;
                cursor.closed = false;
                cursor.current = map_point(transform, end);
            }
            PathVerb::Cubic => {
                let first = (points[point_index].x, points[point_index].y);
                let second = (points[point_index + 1].x, points[point_index + 1].y);
                let end = (points[point_index + 2].x, points[point_index + 2].y);
                point_index += 3;
                path.cubic_to(
                    map_point(transform, first),
                    map_point(transform, second),
                    map_point(transform, end),
                );
                current = end;
                cursor.empty = false;
                cursor.closed = false;
                cursor.current = map_point(transform, end);
            }
            PathVerb::Close => {
                path.close();
                current = contour_start;
                cursor.closed = true;
            }
        }
        first_verb = false;
    }
}

// Cached convexity is not exposed by skia-safe; SkPathBuilder carries it into
// the SkPath it detaches. Without it Skia re-derives concavity from the f32
// quad control points and takes a different antialiasing path than Chrome.
fn force_convexity(path: &skia_safe::Path, convexity: i32) -> skia_safe::Path {
    unsafe {
        let raw = path as *const skia_safe::Path as *const skia_bindings::SkPath;
        let builder = skia_bindings::C_SkPathBuilder_newFromPath(raw);
        if builder.is_null() {
            return path.clone();
        }
        let field = std::ptr::addr_of_mut!((*builder).fConvexity) as *mut i32;
        field.write(convexity);
        let mut out = std::mem::MaybeUninit::<skia_bindings::SkPath>::zeroed();
        skia_bindings::C_SkPathBuilder_detach(builder, std::ptr::null(), out.as_mut_ptr());
        skia_bindings::C_SkPathBuilder_delete(builder);
        std::mem::transmute::<skia_bindings::SkPath, skia_safe::Path>(out.assume_init())
    }
}

fn render(
    surface: &mut Surface,
    transform: Transform,
    source: &Paint,
    shadow: Option<Shadow>,
    draw: impl Fn(&skia_safe::Canvas, &Paint),
) -> PyResult<()> {
    if let Some((rgba, blur, offset_x, offset_y)) = shadow {
        if rgba.3 > 0 && (blur > 0.0 || offset_x != 0.0 || offset_y != 0.0) {
            let mut paint = source.clone();
            paint.set_image_filter(None);
            if blur > 0.0 {
                paint.set_mask_filter(MaskFilter::blur(
                    skia_safe::BlurStyle::Normal,
                    blur * 0.5,
                    Some(false),
                ));
            }
            paint.set_color(Color::from_argb(source.alpha(), 255, 255, 255));
            let color = Color4f::new(
                f32::from(rgba.0) / 255.0,
                f32::from(rgba.1) / 255.0,
                f32::from(rgba.2) / 255.0,
                f32::from(rgba.3) / 255.0,
            );
            if let Some(filter) = skia_safe::color_filters::blend_with_color_space(
                color,
                Some(skia_safe::ColorSpace::new_srgb()),
                BlendMode::SrcIn,
            ) {
                paint.set_color_filter(filter);
            }
            let count = surface.canvas().save();
            surface.canvas().translate((offset_x, offset_y));
            surface.canvas().concat(&matrix(transform));
            draw(surface.canvas(), &paint);
            surface.canvas().restore_to_count(count);
        }
    }
    let count = surface.canvas().save();
    surface.canvas().concat(&matrix(transform));
    draw(surface.canvas(), source);
    surface.canvas().restore_to_count(count);
    Ok(())
}

// Chrome records a lone arc() as an ArcPaintOp and paints it through
// cc::DrawArcImpl: an open arc with drawArc, a closed full circle with
// drawOval, and a closed partial arc as a path.
fn draw_arc_op(
    surface: &mut Surface,
    transform: Transform,
    paint: &Paint,
    shadow: Option<Shadow>,
    plain_fill: bool,
    gpu: bool,
    nums: &[f32],
) -> PyResult<()> {
    if nums.len() < 7 || !nums[..7].iter().all(|value| value.is_finite()) {
        return Ok(());
    }
    let (x, y, radius) = (nums[0], nums[1], nums[2]);
    let (start_input, end_input, anticlockwise) = (nums[3], nums[4], nums[5] != 0.0);
    let closed = nums[6] != 0.0;
    if radius == 0.0 || start_input == end_input {
        return Ok(());
    }
    let (start, end) = blink_arc_range(start_input, end_input, anticlockwise);
    let start_degrees = start * RAD_TO_DEG_F32;
    let sweep_degrees = (end - start) * RAD_TO_DEG_F32;
    let oval = Rect::new(x - radius, y - radius, x + radius, y + radius);
    if !gpu && plain_fill && closed && nearly_equal(sweep_degrees.abs(), 360.0) && axis_aligned(transform) {
        // cc::DrawArcImpl paints a closed full circle with drawOval, which is
        // SkPath::Oval: four clockwise conics starting at the rightmost point.
        let mut local = PathBuilder::new();
        local.arc_to(&oval, 0.0, 180.0, false);
        local.arc_to(&oval, 180.0, 180.0, false);
        let mut device = PathBuilder::new();
        append_mapped_path(&mut device, &local.detach(), transform);
        let determinant = transform.0 * transform.3 - transform.1 * transform.2;
        let convexity = if determinant < 0.0 { 1 } else if determinant > 0.0 { 0 } else { 2 };
        let path = force_convexity(&device.detach(), convexity);
        return render(surface, IDENTITY, paint, shadow, |canvas, paint| {
            canvas.draw_path(&path, paint);
        });
    }
    render(surface, transform, paint, shadow, |canvas, paint| {
        if !closed {
            canvas.draw_arc(oval, start_degrees, sweep_degrees, false, paint);
        } else if nearly_equal(sweep_degrees.abs(), 360.0) {
            canvas.draw_oval(oval, paint);
        } else {
            let mut arc = PathBuilder::new();
            arc.arc_to(oval, start_degrees, sweep_degrees, false);
            arc.close();
            canvas.draw_path(&arc.detach(), paint);
        }
    })
}

#[pyclass(module = "pyv8c._native._native")]
pub struct RasterImage(Image);

#[pymethods]
impl RasterImage {
    #[staticmethod]
    fn decode(encoded: &[u8]) -> Option<Self> {
        let mut codec = skia_safe::codec::Codec::from_data(Data::new_copy(encoded))?;
        let size = codec.dimensions();
        let (width, height) = (size.width, size.height);
        let info = rgba_info(width, height);
        let row_bytes = usize::try_from(width).ok()?.checked_mul(4)?;
        let length = row_bytes.checked_mul(usize::try_from(height).ok()?)?;
        let mut pixels = vec![0u8; length];
        // A corrupt image must not be drawn as opaque black; Chrome leaves the
        // destination untouched when the pixel stream fails to decode.
        if codec.get_pixels_with_options(&info, &mut pixels, row_bytes, None)
            != skia_safe::codec::Result::Success
        {
            return None;
        }
        images::raster_from_data(&info, Data::new_copy(&pixels), row_bytes).map(Self)
    }

    #[staticmethod]
    fn from_rgba(width: i32, height: i32, pixels: &[u8]) -> PyResult<Self> {
        let (stride, length) = row_bytes(width, height)?;
        if length != pixels.len() {
            return Err(invalid_size());
        }
        images::raster_from_data(&rgba_info(width, height), Data::new_copy(pixels), stride)
            .map(Self)
            .ok_or_else(invalid_size)
    }

    #[getter]
    fn size(&self) -> (i32, i32) {
        (self.0.width(), self.0.height())
    }

    fn read<'py>(
        &self,
        py: Python<'py>,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> PyResult<Bound<'py, PyBytes>> {
        read_rgba(py, width, height, |info, pixels, stride| {
            self.0.read_pixels(
                info,
                pixels,
                stride,
                (x, y),
                skia_safe::image::CachingHint::Allow,
            );
        })
    }

    fn crop(&self, bounds: (i32, i32, i32, i32)) -> PyResult<Self> {
        let (x, y, width, height) = bounds;
        let mut surface = make_surface(width, height)?;
        surface
            .canvas()
            .draw_image(&self.0, (-(x as f32), -(y as f32)), None);
        Ok(Self(surface.image_snapshot()))
    }

    fn resize(&self, py: Python<'_>, size: (i32, i32)) -> PyResult<Self> {
        let image = &self.0;
        let resize = || {
            let mut surface = surfaces::raster_n32_premul(size)?;
            surface.canvas().draw_image_rect_with_sampling_options(
                image,
                None,
                Rect::from_size((size.0 as f32, size.1 as f32)),
                SamplingOptions::from(FilterMode::Linear),
                &Paint::default(),
            );
            Some(Self(surface.image_snapshot()))
        };
        // Keep short resizes attached. A deferred image can also decode at this draw.
        let source_pixels = i64::from(image.width()) * i64::from(image.height());
        let target_pixels = i64::from(size.0.max(0)) * i64::from(size.1.max(0));
        if source_pixels.max(target_pixels) >= 512 * 512 {
            py.detach(resize)
        } else {
            resize()
        }
        .ok_or_else(invalid_size)
    }

    fn encode<'py>(
        &self,
        py: Python<'py>,
        kind: &str,
        quality: Option<f32>,
    ) -> PyResult<Bound<'py, PyBytes>> {
        let image = &self.0;
        let data = match kind {
            "image/png" => {
                let mut options = png_encoder::Options::default();
                options.filter_flags = png_encoder::FilterFlag::UP;
                options.z_lib_level = 1;
                py.detach(|| png_encoder::encode_image(None, image, &options))
            }
            "image/jpeg" => {
                let options = jpeg_encoder::Options {
                    quality: (quality.unwrap_or(0.92) * 100.0).round() as u32,
                    alpha_option: jpeg_encoder::AlphaOption::BlendOnBlack,
                    downsample: if quality == Some(1.0) {
                        jpeg_encoder::Downsample::No
                    } else {
                        jpeg_encoder::Downsample::BothDirections
                    },
                    ..Default::default()
                };
                py.detach(|| jpeg_encoder::encode_image(None, image, &options))
            }
            "image/webp" => {
                let options = webp_encoder::Options {
                    compression: if quality == Some(1.0) {
                        webp_encoder::Compression::Lossless
                    } else {
                        webp_encoder::Compression::Lossy
                    },
                    quality: if quality == Some(1.0) {
                        75.0
                    } else {
                        quality.unwrap_or(0.8) * 100.0
                    },
                };
                py.detach(|| webp_encoder::encode_image(None, image, &options))
            }
            _ => None,
        }
        .ok_or_else(|| PyValueError::new_err("Skia image encoding failed"))?;
        Ok(PyBytes::new(py, data.as_bytes()))
    }
}

fn read_rgba<'py>(
    py: Python<'py>,
    width: i32,
    height: i32,
    read: impl FnOnce(&ImageInfo, &mut [u8], usize),
) -> PyResult<Bound<'py, PyBytes>> {
    let (stride, length) = row_bytes(width, height)?;
    PyBytes::new_with(py, length, |pixels| {
        pixels.fill(0);
        if length != 0 {
            read(&rgba_info(width, height), pixels, stride);
        }
        Ok(())
    })
}

struct RasterSurface {
    surface: Sendable<Surface>,
    gpu: bool,
}

#[pyclass(module = "pyv8c._native._native")]
pub struct RasterCanvas {
    surface: Mutex<Option<RasterSurface>>,
    fonts: HashMap<(Face, u32), Font>,
}

fn send_raster_surface(surface: Surface) -> PyResult<Sendable<Surface>> {
    surface
        .wrap_send()
        .map_err(|_| PyValueError::new_err("Skia raster surface is shared"))
}

impl RasterCanvas {
    fn with_raster_surface<T>(
        &mut self,
        draw: impl FnOnce(&mut Surface, Option<&mut crate::gpu::GpuRuntime>) -> T,
    ) -> PyResult<T> {
        // No operation exposes or clones the Surface handle. A snapshot shares pixels
        // with copy-on-write for CPU surfaces, not the handle. PyO3's exclusive borrow
        // serializes access; the mutex makes storage Sync.
        let slot = self
            .surface
            .get_mut()
            .expect("surface mutex is never locked");
        let state = slot
            .take()
            .ok_or_else(|| PyValueError::new_err("Skia raster surface is unavailable"))?;
        let gpu = state.gpu;
        let mut surface = state.surface.into_inner();
        let result = if gpu {
            let runtime = crate::gpu::runtime()
                .ok_or_else(|| PyValueError::new_err("Skia GPU context is unavailable"))?;
            let mut runtime = runtime
                .lock()
                .map_err(|_| PyValueError::new_err("Skia GPU context is unavailable"))?;
            draw(&mut surface, Some(&mut runtime))
        } else {
            draw(&mut surface, None)
        };
        *slot = Some(RasterSurface {
            surface: send_raster_surface(surface)?,
            gpu,
        });
        Ok(result)
    }

    fn with_surface<T>(&mut self, draw: impl FnOnce(&mut Surface) -> T) -> PyResult<T> {
        self.with_raster_surface(|surface, _| draw(surface))
    }

    fn is_gpu_surface(&mut self) -> bool {
        self.surface
            .get_mut()
            .expect("surface mutex is never locked")
            .as_ref()
            .is_some_and(|state| state.gpu)
    }

    fn font(&mut self, face: Face, size: f32) -> &Font {
        self.fonts
            .entry((face, size.to_bits()))
            .or_insert_with_key(|((path, index), _)| {
                let manager = FontMgr::new();
                let loaded = load_typeface(&manager, path, *index);
                let typeface = loaded.or_else(|| {
                    let fallback = manager.legacy_make_typeface(None, skia_safe::FontStyle::normal());
                    fallback
                });
                let mut font = typeface.map_or_else(Font::default, |face| Font::new(face, size));
                font.set_size(size)
                    .set_subpixel(true)
                    .set_hinting(skia_safe::FontHinting::Full)
                    // Blink's macOS FontPlatformData::CreateSkFont uses the
                    // subpixel-antialiased edging that CoreText glyph paths and
                    // stroked text are rasterized through.
                    .set_edging(skia_safe::font::Edging::SubpixelAntiAlias)
                    .set_linear_metrics(true);
                font
            })
    }
}

fn append_verbs(
    path: &mut PathBuilder,
    verbs: &[(String, Vec<f32>)],
    mapped_blinks: bool,
    keep_conics: bool,
) {
    let mut cursor = AppendCursor::new();
    for (op, nums) in verbs {
        match op.as_str() {
            "M" if nums.len() >= 2 => {
                let point = (nums[0], nums[1]);
                path.move_to(point);
                cursor.empty = false;
                cursor.closed = false;
                cursor.current = point;
                cursor.contour_start = point;
            }
            "L" if nums.len() >= 2 => {
                let point = (nums[0], nums[1]);
                path.line_to(point);
                cursor.empty = false;
                cursor.closed = false;
                cursor.current = point;
            }
            "Q" if nums.len() >= 4 => {
                let end = (nums[2], nums[3]);
                path.quad_to((nums[0], nums[1]), end);
                cursor.empty = false;
                cursor.closed = false;
                cursor.current = end;
            }
            "C" if nums.len() >= 6 => {
                let end = (nums[4], nums[5]);
                path.cubic_to((nums[0], nums[1]), (nums[2], nums[3]), end);
                cursor.empty = false;
                cursor.closed = false;
                cursor.current = end;
            }
            "E" => add_ellipse_arc(path, nums),
            "B" if mapped_blinks => {
                if let Some((local, ctm)) = blink_local_path(nums) {
                    append_mapped_path_with_cursor(path, &local, ctm, &mut cursor, keep_conics);
                }
            }
            "B" => add_blink_ellipse(path, nums),
            "Z" => {
                path.close();
                cursor.closed = true;
            }
            _ => {}
        }
    }
}

fn single_blink_convexity(verbs: &[(String, Vec<f32>)]) -> Option<i32> {
    let mut blink = None;
    for (op, nums) in verbs {
        match op.as_str() {
            "Z" => {}
            "B" if blink.is_none() => blink = Some(nums),
            _ => return None,
        }
    }
    let nums = blink?;
    if nums.len() < 14 {
        return None;
    }
    let ctm = (nums[8], nums[9], nums[10], nums[11], nums[12], nums[13]);
    if !axis_aligned(ctm) {
        return None;
    }
    let (start, end) = blink_arc_range(nums[5], nums[6], nums[7] != 0.0);
    let sweep = end - start;
    if sweep == 0.0 {
        return None;
    }
    let determinant = ctm.0 * ctm.3 - ctm.1 * ctm.2;
    if determinant == 0.0 {
        return Some(2);
    }
    let direction = i32::from(sweep < 0.0);
    Some(if determinant < 0.0 { 1 - direction } else { direction })
}

#[pymethods]
impl RasterCanvas {
    #[new]
    #[pyo3(signature = (width, height, gpu = false))]
    fn new(width: i32, height: i32, gpu: bool) -> PyResult<Self> {
        row_bytes(width, height)?;
        let (surface, gpu) = if gpu {
            match crate::gpu::create_surface(width, height) {
                Some(surface) => (surface, true),
                None => (make_surface(width, height)?, false),
            }
        } else {
            (make_surface(width, height)?, false)
        };
        Ok(Self {
            surface: Mutex::new(Some(RasterSurface {
                surface: send_raster_surface(surface)?,
                gpu,
            })),
            fonts: HashMap::new(),
        })
    }

    fn snapshot(&mut self) -> PyResult<RasterImage> {
        self.with_raster_surface(|surface, runtime| -> PyResult<RasterImage> {
            let Some(runtime) = runtime else {
                return Ok(RasterImage(surface.image_snapshot()));
            };
            if !runtime.flush() {
                return Err(PyValueError::new_err("Skia could not flush the GPU canvas"));
            }
            let (width, height) = (surface.width(), surface.height());
            let (stride, length) = row_bytes(width, height)?;
            let info = ImageInfo::new(
                (width, height),
                ColorType::RGBA8888,
                AlphaType::Premul,
                None,
            );
            let mut pixels = vec![0u8; length];
            if !surface.read_pixels(&info, &mut pixels, stride, (0, 0)) {
                return Err(PyValueError::new_err("Skia could not read the GPU canvas"));
            }
            let image = images::raster_from_data(&info, Data::new_copy(&pixels), stride)
                .ok_or_else(invalid_size)?;
            Ok(RasterImage(image))
        })?
    }

    fn draw_rect(
        &mut self,
        bounds: Bounds,
        transform: Transform,
        rgba: Rgba,
        gradient: Option<Gradient>,
        blend: &str,
        stroke: Option<Stroke>,
        shadow: Option<Shadow>,
        alpha: f32,
    ) -> PyResult<()> {
        let paint = with_alpha(brush(rgba, gradient, blend, stroke), alpha);
        self.with_surface(|surface| {
            render(surface, transform, &paint, shadow, |canvas, paint| {
                canvas.draw_rect(rect(bounds), paint);
            })
        })?
    }

    fn draw_path(
        &mut self,
        parts: Vec<Vec<(f32, f32)>>,
        rgba: Rgba,
        gradient: Option<Gradient>,
        blend: &str,
        stroke: Option<Stroke>,
        even_odd: bool,
        shadow: Option<Shadow>,
        alpha: f32,
    ) -> PyResult<()> {
        let mut path = PathBuilder::new();
        if even_odd {
            path.set_fill_type(PathFillType::EvenOdd);
        }
        for part in parts {
            let closed = part.len() > 1 && part.first() == part.last();
            let points: Vec<_> = part.into_iter().map(Point::from).collect();
            path.add_polygon(&points, closed);
        }
        let paint = with_alpha(brush(rgba, gradient, blend, stroke), alpha);
        let path = path.detach();
        self.with_surface(|surface| {
            render(surface, (1.0, 0.0, 0.0, 1.0, 0.0, 0.0), &paint, shadow,
                   |canvas, paint| {
                canvas.draw_path(&path, paint);
            })
        })?
    }

    fn draw_verbs(
        &mut self,
        verbs: Vec<(String, Vec<f32>)>,
        rgba: Rgba,
        gradient: Option<Gradient>,
        blend: &str,
        stroke: Option<Stroke>,
        even_odd: bool,
        shadow: Option<Shadow>,
        alpha: f32,
        transform: Transform,
    ) -> PyResult<()> {
        let plain_fill = gradient.is_none() && stroke.is_none() && shadow.is_none();
        let paint = with_alpha(brush(rgba, gradient, blend, stroke), alpha);
        let gpu = self.is_gpu_surface();
        if verbs.len() == 1 && verbs[0].0 == "A" {
            return self.with_surface(|surface| {
                draw_arc_op(surface, transform, &paint, shadow, plain_fill, gpu, &verbs[0].1)
            })?;
        }
        let conic_fill = plain_fill && verbs.iter().any(|(op, _)| op == "B");
        let mut path = PathBuilder::new();
        if even_odd {
            path.set_fill_type(PathFillType::EvenOdd);
        }
        append_verbs(&mut path, &verbs, conic_fill, gpu);
        let path = path.detach();
        if conic_fill {
            let path = if gpu {
                path
            } else {
                match single_blink_convexity(&verbs) {
                    Some(convexity) => force_convexity(&path, convexity),
                    None => path,
                }
            };
            return self.with_surface(|surface| {
                render(surface, IDENTITY, &paint, None, |canvas, paint| {
                    canvas.draw_path(&path, paint);
                })
            })?;
        }
        let local = if transform != IDENTITY {
            matrix(transform).invert().map(|inverse| path.make_transform(&inverse))
        } else {
            None
        };
        self.with_surface(|surface| {
            render(surface, transform, &paint, shadow, |canvas, paint| {
                if let Some(local) = local.as_ref() {
                    canvas.draw_path(local, paint);
                } else {
                    canvas.draw_path(&path, paint);
                }
            })
        })?
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        text: &str,
        point: (f32, f32),
        transform: Transform,
        face: (String, u32, f32),
        anchors: (char, char),
        rgba: Rgba,
        gradient: Option<Gradient>,
        blend: &str,
        stroke: Option<Stroke>,
        shaped: Option<(f32, Vec<GlyphRun>)>,
        shadow: Option<Shadow>,
        alpha: f32,
    ) -> PyResult<()> {
        let (path, index, size) = face;
        let font = self.font((path, index), size).clone();
        let paint = with_alpha(brush(rgba, gradient, blend, stroke), alpha);
        let metrics = font.metrics().1;
        let width = shaped
            .as_ref()
            .map_or_else(|| font.measure_str(text, None).0, |run| run.0);
        let x = point.0
            - match anchors.0 {
                'm' => width * 0.5,
                'r' => width,
                _ => 0.0,
            };
        let y = point.1
            - match anchors.1 {
                'a' => metrics.ascent,
                'm' => (metrics.ascent + metrics.descent) * 0.5,
                'd' => metrics.descent,
                _ => 0.0,
            };
        if let Some((_, runs)) = shaped {
            let mut builder = skia_safe::TextBlobBuilder::new();
            for (face, glyphs, positions, run_size) in runs {
                if glyphs.is_empty() || glyphs.len() != positions.len() {
                    continue;
                }
                let (dst_glyphs, dst_positions) =
                    builder.alloc_run_pos(self.font(face, run_size), glyphs.len(), None);
                dst_glyphs.copy_from_slice(&glyphs);
                for (output, point) in dst_positions.iter_mut().zip(positions) {
                    *output = Point::from(point);
                }
            }
            if let Some(blob) = builder.make() {
                self.with_surface(|surface| {
                    render(surface, transform, &paint, shadow, |canvas, paint| {
                        canvas.draw_text_blob(&blob, (x, y), paint);
                    })
                })??;
            }
        } else {
            self.with_surface(|surface| {
                render(surface, transform, &paint, shadow, |canvas, paint| {
                    canvas.draw_str(text, (x, y), &font, paint);
                })
            })??;
        }
        Ok(())
    }

    fn draw_image(
        &mut self,
        image: &RasterImage,
        source: Bounds,
        destination: Bounds,
        transform: Transform,
        blend: &str,
        smoothing: bool,
        shadow: Option<Shadow>,
        alpha: f32,
        legacy_cpu: bool,
        gpu_surface: bool,
    ) -> PyResult<()> {
        let mut paint = Paint::default();
        paint.set_blend_mode(blend_mode(blend));
        let paint = with_alpha(paint, alpha);
        if smoothing && shadow.is_none() && blend == "source-over" {
            let alpha = paint.alpha();
            let sampled = self.with_raster_surface(|surface, runtime| {
                if runtime.is_some() {
                    // A GPU target samples with Skia's GPU pipeline below.
                    return false;
                }
                if gpu_surface {
                    crate::canvas_image::draw_image_gpu(
                        surface, &image.0, source, destination, transform, alpha,
                    )
                } else if legacy_cpu {
                    crate::canvas_image::draw_image(
                        surface, &image.0, source, destination, transform, alpha,
                    )
                } else {
                    false
                }
            })?;
            if sampled {
                return Ok(());
            }
        }
        let filter = if smoothing { FilterMode::Linear } else { FilterMode::Nearest };
        self.with_surface(|surface| {
            render(surface, transform, &paint, shadow, |canvas, paint| {
                canvas.draw_image_rect_with_sampling_options(
                    &image.0,
                    Some((&rect(source), SrcRectConstraint::Fast)),
                    rect(destination),
                    SamplingOptions::from(filter),
                    paint,
                );
            })
        })?
    }

    fn read<'py>(
        &mut self,
        py: Python<'py>,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> PyResult<Bound<'py, PyBytes>> {
        self.with_raster_surface(|surface, runtime| -> PyResult<Bound<'py, PyBytes>> {
            let gpu = runtime.is_some();
            if let Some(runtime) = runtime {
                if !runtime.flush() {
                    return Err(PyValueError::new_err("Skia could not flush the GPU canvas"));
                }
            }
            read_rgba(py, width, height, |info, pixels, stride| {
                if !gpu {
                    surface.read_pixels(info, pixels, stride, (x, y));
                    return;
                }
                // GPU readback to unpremul truncates; read premul and convert
                // through the same Skia path as a CPU raster image.
                let premul_info = ImageInfo::new(
                    (width, height),
                    ColorType::RGBA8888,
                    AlphaType::Premul,
                    None,
                );
                let mut premul = vec![0u8; pixels.len()];
                if !surface.read_pixels(&premul_info, &mut premul, stride, (x, y)) {
                    return;
                }
                let Some(image) =
                    images::raster_from_data(&premul_info, Data::new_copy(&premul), stride)
                else {
                    return;
                };
                image.read_pixels(
                    info,
                    pixels,
                    stride,
                    (0, 0),
                    skia_safe::image::CachingHint::Allow,
                );
            })
        })?
    }

    fn write(
        &mut self,
        offset: (i32, i32),
        size: (i32, i32),
        pixels: &[u8],
        crop: (i32, i32, i32, i32),
    ) -> PyResult<()> {
        let (stride, length) = row_bytes(size.0, size.1)?;
        let (left, top, right, bottom) = crop;
        if length != pixels.len()
            || left < 0
            || top < 0
            || right > size.0
            || bottom > size.1
            || right <= left
            || bottom <= top
        {
            return Err(invalid_size());
        }
        let start = top as usize * stride + left as usize * 4;
        let written = self.with_raster_surface(|surface, runtime| {
            if surface.canvas().write_pixels(
                &rgba_info(right - left, bottom - top),
                &pixels[start..],
                stride,
                offset,
            ) {
                return true;
            }
            if runtime.is_none() {
                return false;
            }
            // GPU surfaces reject SkCanvas::writePixels: replace the clipped
            // rectangle with a Src-blended 1:1 image draw instead.
            let Some(image) = images::raster_from_data(
                &rgba_info(size.0, size.1),
                Data::new_copy(pixels),
                stride,
            ) else {
                return false;
            };
            let mut paint = Paint::default();
            paint.set_blend_mode(BlendMode::Src);
            paint.set_anti_alias(false);
            let canvas = surface.canvas();
            let count = canvas.save();
            canvas.reset_matrix();
            canvas.draw_image_rect_with_sampling_options(
                &image,
                Some((
                    &Rect::new(left as f32, top as f32, right as f32, bottom as f32),
                    SrcRectConstraint::Fast,
                )),
                Rect::new(
                    (offset.0 + left) as f32,
                    (offset.1 + top) as f32,
                    (offset.0 + right) as f32,
                    (offset.1 + bottom) as f32,
                ),
                SamplingOptions::from(FilterMode::Nearest),
                &paint,
            );
            canvas.restore_to_count(count);
            true
        })?;
        if written {
            Ok(())
        } else {
            Err(PyValueError::new_err(
                "Skia could not write the canvas pixels",
            ))
        }
    }
}

