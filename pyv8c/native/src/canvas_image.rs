//! Chrome 2D canvas `drawImage` sampling paths.
//!
//! Chrome builds Skia with SK_ENABLE_LEGACY_SHADERCONTEXT. A CPU-backed 2D
//! context (``willReadFrequently``) drawing a CPU-backed image with a
//! scale+translate matrix samples it through SkBitmapProcState: 4-bit bilinear
//! weights, truncating interpolation and the legacy blitter's src-over. A CPU
//! context drawing a GPU-backed image goes through SkRasterPipeline, which
//! rust-skia's CPU raster pipeline already reproduces.
//!
//! A GPU-backed 2D context (the default) samples through fixed-point texture
//! coordinates with 8 subtexel bits, exact integer bilinear weights, and the
//! hardware's asymmetric unorm8 conversion. This module reproduces both Chrome
//! CPU and GPU paths for opaque src-over draws; anything else declines and
//! stays on Skia.

use skia_safe::{AlphaType, ColorType, Image, ImageInfo, Pixmap, Surface};

type Bounds = (f32, f32, f32, f32);
type Transform = (f32, f32, f32, f32, f32, f32);

const ONE: i32 = 1 << 16; // SK_Fixed1
const FIXED3232_SCALE: f32 = 4294967296.0; // 2^32
const HALF3232: i64 = 1 << 31; // 0.5 in 32.32
const MAX_HI: i64 = 32767;
const MIN_HI: i64 = -32768;
const NEARLY_ZERO_TOL: f32 = 1.0 / 32768.0;
const INTEGRAL_TOL: f32 = 1.0 / 256.0;
const GPU_FRACTION_BITS: i64 = 8;
const GPU_ONE: i64 = 1 << GPU_FRACTION_BITS;
const GPU_AREA: i64 = GPU_ONE * GPU_ONE;
const GPU_EDGE_TOL: f32 = 1e-4;

// SkFloatToFixed3232: float multiply by 2^32, then truncating cast.
fn fixed3232(value: f32) -> i64 {
    (value * FIXED3232_SCALE) as i64
}

// sk_fixed3232_saturate2fixed followed by SkFixed3232ToFixed.
fn saturate_to_fixed(x: i64) -> i32 {
    let x = if (x >> 32) < MAX_HI { x } else { MAX_HI << 32 };
    let x = if (x >> 32) > MIN_HI { x } else { MIN_HI << 32 };
    (x >> 16) as i32
}

// ClampX_ClampY pack: low texel, high texel and the 4-bit bilinear weight.
fn pack(f: i32, max: i32) -> (i32, i32, u32) {
    let low = (f >> 16).clamp(0, max);
    let weight = ((f >> 12) & 0xf) as u32;
    let high = (f.wrapping_add(ONE) >> 16).clamp(0, max);
    (low, high, weight)
}

// S32_alpha_D32_filter_DX's filter_and_scale_by_alpha (portable/NEON math).
fn interpolate(
    a00: &[u8],
    a01: &[u8],
    a10: &[u8],
    a11: &[u8],
    wx: u32,
    wy: u32,
    alpha_scale: u32,
    out: &mut [u8; 4],
) {
    let (wx0, wy0) = (16 - wx, 16 - wy);
    for channel in 0..4 {
        let sum = u32::from(a00[channel]) * wy0 * wx0
            + u32::from(a01[channel]) * wy0 * wx
            + u32::from(a10[channel]) * wy * wx0
            + u32::from(a11[channel]) * wy * wx;
        let value = sum >> 8;
        out[channel] = if alpha_scale < 256 {
            ((value * alpha_scale) >> 8) as u8
        } else {
            value as u8
        };
    }
}

// SkPMSrcOver in blit_row_s32a_opaque: NEON's SkMulDiv255Round rounds, the
// SSE/portable variant truncates.
#[cfg(target_arch = "aarch64")]
fn blend_channel(src: u8, dst: u8, src_alpha: u8) -> u8 {
    let product = u32::from(255 - src_alpha) * u32::from(dst);
    let add = (product + ((product + 128) >> 8) + 128) >> 8;
    (u32::from(src) + add).min(255) as u8
}

#[cfg(not(target_arch = "aarch64"))]
fn blend_channel(src: u8, dst: u8, src_alpha: u8) -> u8 {
    let add = (u32::from(dst) * u32::from(256 - src_alpha)) >> 8;
    (u32::from(src) + add).min(255) as u8
}

fn blend_pixel(dst: &mut [u8], src: &[u8; 4]) {
    let src_alpha = src[3];
    for channel in 0..4 {
        dst[channel] = blend_channel(src[channel], dst[channel], src_alpha);
    }
}

// SkRect::round of a mapped edge: floor(x + 0.5).
fn round_int(value: f32) -> i32 {
    (f64::from(value) + 0.5).floor() as i32
}

struct Placement<'a> {
    pixmap: Pixmap<'a>,
    width: i32,
    height: i32,
    msx: f32,
    msy: f32,
    mtx: f32,
    mty: f32,
    inv_sx: f32,
    inv_sy: f32,
    inv_tx: f32,
    inv_ty: f32,
}

fn placement<'a>(
    surface: &Surface,
    image: &'a Image,
    source: Bounds,
    destination: Bounds,
    transform: Transform,
) -> Option<Placement<'a>> {
    let (a, b, c, d, e, f) = transform;
    // Skewed or rotated draws are antialiased; Chrome keeps them on SkRasterPipeline.
    if b != 0.0 || c != 0.0 || ![a, b, c, d, e, f].iter().all(|value| value.is_finite()) {
        return None;
    }
    let (sx, sy, sw, sh) = source;
    let (dx, dy) = (destination.0, destination.1);
    let (dw, dh) = (destination.2 - dx, destination.3 - dy);
    // ShouldDrawImageAntialiased: sub-pixel destinations take the AA path.
    if dw.abs() * a.abs() < 1.0 || dh.abs() * d.abs() < 1.0 {
        return None;
    }
    let (width, height) = (image.width(), image.height());
    if width <= 0 || height <= 0 || width > 0x3FFF || height > 0x3FFF {
        return None;
    }
    // Blink clips partly out-of-bounds source rects before drawing.
    if sw <= 0.0 || sh <= 0.0 || sx < 0.0 || sy < 0.0
        || sx + sw > width as f32 || sy + sh > height as f32
    {
        return None;
    }
    if image.color_space().is_some() || surface.image_info().color_space().is_some() {
        return None;
    }
    let pixmap = image.peek_pixels()?;
    if !matches!(pixmap.color_type(), ColorType::RGBA8888 | ColorType::BGRA8888)
        || pixmap.alpha_type() != AlphaType::Premul
    {
        return None;
    }

    // SkMatrix::RectToRect(source, destination): scale + translate, f32.
    let rsx = dw / sw;
    let rsy = dh / sh;
    let rtx = dx - sx * rsx;
    let rty = dy - sy * rsy;
    // SkMatrix::setConcat for scale + translate.
    let msx = a * rsx;
    let msy = d * rsy;
    let mtx = a * rtx + e;
    let mty = d * rty + f;
    if !msx.is_finite() || !msy.is_finite() || !mtx.is_finite() || !mty.is_finite()
        || msx == 0.0 || msy == 0.0
    {
        return None;
    }
    // SkMatrix::invert for scale + translate.
    let inv_sx = 1.0f32 / msx;
    let inv_sy = 1.0f32 / msy;
    let inv_tx = -mtx * inv_sx;
    let inv_ty = -mty * inv_sy;
    if !inv_sx.is_finite() || !inv_sy.is_finite()
        || !inv_tx.is_finite() || !inv_ty.is_finite()
    {
        return None;
    }
    Some(Placement {
        pixmap,
        width,
        height,
        msx,
        msy,
        mtx,
        mty,
        inv_sx,
        inv_sy,
        inv_tx,
        inv_ty,
    })
}

// SkDraw::drawRect maps the destination rect by the CTM.
fn device_bounds(destination: Bounds, transform: Transform) -> (f32, f32, f32, f32) {
    let (a, _, _, d, e, f) = transform;
    let (dx, dy) = (destination.0, destination.1);
    let (dw, dh) = (destination.2 - dx, destination.3 - dy);
    let mut left = dx * a + e;
    let mut right = (dx + dw) * a + e;
    if left > right {
        std::mem::swap(&mut left, &mut right);
    }
    let mut top = dy * d + f;
    let mut bottom = (dy + dh) * d + f;
    if top > bottom {
        std::mem::swap(&mut top, &mut bottom);
    }
    (left, top, right, bottom)
}

fn read_surface_rect(
    surface: &mut Surface,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) -> Option<(ImageInfo, Vec<u8>, usize)> {
    let columns = (right - left) as usize;
    let row_bytes = columns * 4;
    let info = ImageInfo::new(
        (right - left, bottom - top),
        surface.image_info().color_type(),
        AlphaType::Premul,
        None,
    );
    let mut pixels = vec![0u8; row_bytes * (bottom - top) as usize];
    if !surface.read_pixels(&info, &mut pixels, row_bytes, (left, top)) {
        return None;
    }
    Some((info, pixels, row_bytes))
}

fn write_surface_rect(
    surface: &mut Surface,
    info: &ImageInfo,
    pixels: &mut [u8],
    row_bytes: usize,
    left: i32,
    top: i32,
) -> bool {
    match Pixmap::new(info, pixels, row_bytes) {
        Some(pixmap) => {
            surface.write_pixels_from_pixmap(&pixmap, (left, top));
            true
        }
        None => false,
    }
}

/// Draws a CPU-backed `image` over a CPU-backed `surface` with Chrome's legacy
/// bitmap-proc shader. Returns `false` when Chrome would not use that path,
/// leaving the draw to Skia's raster pipeline.
pub fn draw_image(
    surface: &mut Surface,
    image: &Image,
    source: Bounds,
    destination: Bounds,
    transform: Transform,
    paint_alpha: u8,
) -> bool {
    let Some(mut placed) = placement(surface, image, source, destination, transform) else {
        return false;
    };
    // SkBitmapProcState::init turns a nearly 1:1 matrix into a pure translate
    // and drops filtering altogether when that translate is integral.
    if (placed.msx - 1.0).abs() <= NEARLY_ZERO_TOL
        && (placed.msy - 1.0).abs() <= NEARLY_ZERO_TOL
    {
        placed.inv_sx = 1.0;
        placed.inv_sy = 1.0;
        placed.inv_tx = -placed.mtx;
        placed.inv_ty = -placed.mty;
        if (placed.inv_tx - placed.inv_tx.round()).abs() <= INTEGRAL_TOL
            && (placed.inv_ty - placed.inv_ty.round()).abs() <= INTEGRAL_TOL
        {
            return false;
        }
    }

    // SkDraw::drawRect maps the destination rect by the CTM and rounds it.
    let (left, top, right, bottom) = device_bounds(destination, transform);
    let left = round_int(left).max(0);
    let right = round_int(right).min(surface.width());
    let top = round_int(top).max(0);
    let bottom = round_int(bottom).min(surface.height());
    if left >= right || top >= bottom {
        return true;
    }

    let Some((info, mut pixels, row_bytes)) = read_surface_rect(surface, left, top, right, bottom)
    else {
        return false;
    };
    let columns = (right - left) as usize;
    let src_stride = placed.pixmap.row_bytes();
    let src_ptr = placed.pixmap.addr() as *const u8;
    // The pixmap stays borrowed for the whole call.
    let src = unsafe {
        std::slice::from_raw_parts(src_ptr, src_stride * placed.height as usize)
    };
    let (max_x, max_y) = (placed.width - 1, placed.height - 1);
    let dx32 = fixed3232(placed.inv_sx);
    let alpha_scale = u32::from(paint_alpha) + 1; // SkAlpha255To256
    for y in top..bottom {
        let point_y = (y as f32) + 0.5;
        let (y0, y1, wy) = pack(
            saturate_to_fixed(fixed3232(point_y * placed.inv_sy + placed.inv_ty) - HALF3232),
            max_y,
        );
        let (row0, row1) = (y0 as usize * src_stride, y1 as usize * src_stride);
        let point_x = (left as f32) + 0.5;
        let mut fx = fixed3232(point_x * placed.inv_sx + placed.inv_tx) - HALF3232;
        let dst_row = &mut pixels[(y - top) as usize * row_bytes..][..row_bytes];
        for column in 0..columns {
            let (x0, x1, wx) = pack(saturate_to_fixed(fx), max_x);
            fx = fx.wrapping_add(dx32);
            let (x0, x1) = (x0 as usize * 4, x1 as usize * 4);
            let mut sampled = [0u8; 4];
            interpolate(
                &src[row0 + x0..],
                &src[row0 + x1..],
                &src[row1 + x0..],
                &src[row1 + x1..],
                wx,
                wy,
                alpha_scale,
                &mut sampled,
            );
            blend_pixel(&mut dst_row[column * 4..], &sampled);
        }
    }

    write_surface_rect(surface, &info, &mut pixels, row_bytes, left, top)
}

// Hardware texture coordinates carry 8 fractional texel bits, rounded half up.
fn fixed_coord(value: f32) -> i64 {
    (value * GPU_ONE as f32 + 0.5).floor() as i64
}

// ClampX_ClampY in 8-bit subtexel units: low texel, high texel, high weight.
fn gpu_axis(coord: i64, max: i32) -> (usize, usize, i64) {
    let offset = coord - (GPU_ONE / 2);
    if offset <= 0 {
        return (0, 0, 0);
    }
    let last = i64::from(max) * GPU_ONE;
    if offset >= last {
        return (max as usize, max as usize, 0);
    }
    let low = (offset / GPU_ONE) as usize;
    (low, low + 1, offset % GPU_ONE)
}

// Hardware unorm8 conversion: the rounding threshold is folded toward 128 for
// values below 128 and away from it above 128 (8-bit units, 1/32 bias).
fn unorm8(total: i64, high: bool) -> u8 {
    let bias = if high { 120 * 256 } else { 136 * 256 };
    ((total + bias) >> 16).clamp(0, 255) as u8
}

/// Draws an opaque `image` over a GPU-backed `surface` with Chrome's hardware
/// linear sampler. Returns `false` when the draw needs features this path does
/// not reproduce, leaving it to Skia.
pub fn draw_image_gpu(
    surface: &mut Surface,
    image: &Image,
    source: Bounds,
    destination: Bounds,
    transform: Transform,
    paint_alpha: u8,
) -> bool {
    if paint_alpha != 255 {
        return false;
    }
    let Some(placed) = placement(surface, image, source, destination, transform) else {
        return false;
    };
    let (left, top, right, bottom) = device_bounds(destination, transform);
    if ![left, top, right, bottom]
        .iter()
        .all(|edge| (edge - edge.round()).abs() <= GPU_EDGE_TOL)
    {
        return false;
    }
    let left = round_int(left).max(0);
    let right = round_int(right).min(surface.width());
    let top = round_int(top).max(0);
    let bottom = round_int(bottom).min(surface.height());
    if left >= right || top >= bottom {
        return true;
    }

    let src_stride = placed.pixmap.row_bytes();
    let src_ptr = placed.pixmap.addr() as *const u8;
    // The pixmap stays borrowed for the whole call.
    let src = unsafe {
        std::slice::from_raw_parts(src_ptr, src_stride * placed.height as usize)
    };
    let source_row = placed.width as usize * 4;
    if (0..placed.height as usize).any(|y| {
        src[y * src_stride..][..source_row]
            .chunks_exact(4)
            .any(|pixel| pixel[3] != 255)
    }) {
        return false;
    }

    let Some((info, mut pixels, row_bytes)) = read_surface_rect(surface, left, top, right, bottom)
    else {
        return false;
    };
    let columns = (right - left) as usize;
    let (max_x, max_y) = (placed.width - 1, placed.height - 1);
    for y in top..bottom {
        let point_y = (y as f32) + 0.5;
        let (y0, y1, wy) = gpu_axis(
            fixed_coord(point_y * placed.inv_sy + placed.inv_ty),
            max_y,
        );
        let wy0 = GPU_ONE - wy;
        let (row0, row1) = (y0 * src_stride, y1 * src_stride);
        let dst_row = &mut pixels[(y - top) as usize * row_bytes..][..row_bytes];
        for column in 0..columns {
            let point_x = ((left + column as i32) as f32) + 0.5;
            let (x0, x1, wx) = gpu_axis(
                fixed_coord(point_x * placed.inv_sx + placed.inv_tx),
                max_x,
            );
            let wx0 = GPU_ONE - wx;
            let weights = [wx0 * wy0, wx * wy0, wx0 * wy, wx * wy];
            let offsets = [
                row0 + x0 * 4,
                row0 + x1 * 4,
                row1 + x0 * 4,
                row1 + x1 * 4,
            ];
            for channel in 0..4 {
                let total: i64 = (0..4)
                    .map(|tap| i64::from(src[offsets[tap] + channel]) * weights[tap])
                    .sum();
                dst_row[column * 4 + channel] =
                    unorm8(total, total >= 128 * GPU_AREA);
            }
        }
    }
    write_surface_rect(surface, &info, &mut pixels, row_bytes, left, top)
}
