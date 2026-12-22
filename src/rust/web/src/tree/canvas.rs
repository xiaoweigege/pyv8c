//! A bitmap is owned by the canvas node. Moving the node preserves it,
//! cloning the node copies only its attributes, and resizing resets drawing
//! state without replacing the 2D context seen by script.
use super::{
    Argument, NodeId, ResultValue as Value, Tree,
    style::{self, values},
};
use crate::Object;
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::ZlibEncoder};
use std::io::Write;

// Bound work and allocation per surface, including when exporting a blank
// canvas directly from untrusted width and height content attributes.
const MAX_PIXELS: usize = 4096 * 4096;
const MAX_SIDE: usize = 32_767;

#[derive(Clone, Copy)]
struct Paint {
    fill: [u8; 4],
    alpha: f64,
}
impl Default for Paint {
    fn default() -> Self {
        Self {
            fill: [0, 0, 0, 255],
            alpha: 1.,
        }
    }
}

#[derive(Default)]
pub struct Surface {
    opaque: bool,
    paint: Paint,
    stack: Vec<Paint>,
    pixels: Vec<u8>,
}

fn default_dimension(key: &str) -> u32 {
    if key == "width" { 300 } else { 150 }
}
impl Tree {
    fn dimension(&self, node: NodeId, key: &str) -> u32 {
        let default = default_dimension(key);
        let Some(raw) = self[node].attr(key) else {
            return default;
        };
        let raw = raw.trim_ascii_start();
        let sign = usize::from(raw.starts_with(['+', '-']));
        let len = sign + raw[sign..].bytes().take_while(u8::is_ascii_digit).count();
        raw[..len]
            .parse::<i32>()
            .ok()
            .and_then(|v| v.try_into().ok())
            .unwrap_or(default)
    }
    pub(super) fn canvas_dimension(
        &mut self,
        node: NodeId,
        key: &str,
        write: bool,
        args: &[Argument],
    ) -> Option<Value> {
        if !write {
            return Some(Value::Number(self.dimension(node, key).into()));
        }
        let [Argument::Index(n)] = args else {
            return None;
        };
        let size = if *n > i32::MAX as u32 {
            default_dimension(key)
        } else {
            *n
        };
        self.set_attr(node, key, Some(&size.to_string()));
        Some(Value::Undefined)
    }
    fn bitmap_size(&self, node: NodeId) -> Option<(usize, usize)> {
        let w = self.dimension(node, "width") as usize;
        let h = self.dimension(node, "height") as usize;
        (w > 0 && h > 0 && w <= MAX_SIDE && h <= MAX_SIDE && w * h <= MAX_PIXELS).then_some((w, h))
    }
    pub fn create_canvas_context(&mut self, node: NodeId, alpha: bool) -> Object {
        self.canvases.entry(node).or_insert_with(|| Surface {
            opaque: !alpha,
            ..Default::default()
        });
        Object::new("CanvasRenderingContext2D", None, ())
    }
    pub fn canvas_surface(&mut self, node: NodeId) -> Option<&mut Surface> {
        self.canvases.get_mut(&node)
    }
    // Count retained allocation capacity, not nominal canvas dimensions:
    // transparent/untouched canvases and clipped draws need no pixel buffer.
    pub fn external_bytes(&self) -> usize {
        self.canvas_bytes
    }
    fn update_surface(&mut self, node: NodeId, update: impl FnOnce(&mut Surface)) {
        if let Some(surface) = self.canvases.get_mut(&node) {
            let previous = surface.capacity();
            update(surface);
            self.canvas_bytes = self.canvas_bytes - previous + surface.capacity();
        }
    }
    pub fn canvas_save(&mut self, node: NodeId) {
        self.update_surface(node, |s| s.stack.push(s.paint));
    }
    pub fn canvas_reset(&mut self, node: NodeId) {
        self.update_surface(node, |s| {
            *s = Surface {
                opaque: s.opaque,
                ..Default::default()
            };
        });
    }
    pub fn canvas_fill_style(
        &mut self,
        node: NodeId,
        value: &str,
        viewport: Option<style::Viewport>,
    ) -> Option<()> {
        let value = value.trim();
        let color = if value.eq_ignore_ascii_case("currentcolor") {
            let color = style::View::Computed(node, false).named(self, "color", None, viewport);
            Some(match color {
                Some(Value::Text(s)) => values::rgba(&s).unwrap_or([0, 0, 0, 255]),
                _ => [0, 0, 0, 255],
            })
        } else {
            values::rgba(value)
        };
        if let Some(color) = color {
            self.canvas_surface(node)?.paint.fill = color;
        }
        Some(())
    }
    pub fn canvas_rect(&mut self, node: NodeId, clear: bool, rect: [f64; 4]) {
        if let Some((width, height)) = self.bitmap_size(node) {
            self.update_surface(node, |s| s.rect(width, height, clear, rect));
        }
    }
    pub fn canvas_data_url(&self, node: NodeId) -> String {
        let Some((width, height)) = self.bitmap_size(node) else {
            return "data:,".into();
        };
        let empty = Surface::default();
        self.canvases
            .get(&node)
            .unwrap_or(&empty)
            .png(width, height)
            .map(|bytes| {
                let mut url = String::from("data:image/png;base64,");
                STANDARD.encode_string(bytes, &mut url);
                url
            })
            .unwrap_or_else(|_| "data:,".into())
    }
}

impl Surface {
    pub(super) fn capacity(&self) -> usize {
        self.pixels.capacity() + self.stack.capacity() * size_of::<Paint>()
    }
    pub fn restore(&mut self) {
        if let Some(paint) = self.stack.pop() {
            self.paint = paint;
        }
    }
    pub fn fill_style(&self) -> String {
        match self.paint.fill {
            [r, g, b, 255] => format!("#{r:02x}{g:02x}{b:02x}"),
            color => values::serialize_color(color),
        }
    }
    pub fn global_alpha(&self) -> f64 {
        self.paint.alpha
    }
    pub fn set_global_alpha(&mut self, alpha: f64) {
        if (0.0..=1.0).contains(&alpha) {
            self.paint.alpha = alpha;
        }
    }
    fn blank(&self) -> [u8; 4] {
        [0, 0, 0, if self.opaque { 255 } else { 0 }]
    }
    fn rect(&mut self, width: usize, height: usize, clear: bool, rect: [f64; 4]) {
        let [x, y, w, h] = rect;
        if w == 0. || h == 0. || !rect.into_iter().all(f64::is_finite) {
            return;
        }
        let clip = |p: f64, size: f64, limit: usize| {
            (p.min(p + size).max(0.), p.max(p + size).min(limit as f64))
        };
        let (left, right) = clip(x, w, width);
        let (top, bottom) = clip(y, h, height);
        if left >= right || top >= bottom {
            return;
        }
        let blank = self.blank();
        let color = if clear { blank } else { self.paint.fill };
        let alpha = if clear {
            1.
        } else {
            self.paint.alpha * f64::from(color[3]) / 255.
        };
        if alpha == 0. || (clear && self.pixels.is_empty()) {
            return;
        }
        if self.pixels.is_empty() {
            self.pixels = blank.repeat(width * height);
        }
        // Fully covered opaque pixels need no destination read. Edges use
        // fractional coverage, including negative extents and clipped clears.
        let solid = alpha == 1. && [left, top, right, bottom].iter().all(|v| v.fract() == 0.);
        for row in top as usize..bottom.ceil() as usize {
            let start = (row * width + left as usize) * 4;
            let end = (row * width + right.ceil() as usize) * 4;
            let line = &mut self.pixels[start..end];
            if solid {
                line.as_chunks_mut::<4>().0.fill(color);
                continue;
            }
            let dy = bottom.min(row as f64 + 1.) - top.max(row as f64);
            for (index, pixel) in line.chunks_exact_mut(4).enumerate() {
                let col = (left as usize + index) as f64;
                let coverage = dy * (right.min(col + 1.) - left.max(col));
                let src = coverage * alpha;
                let dest = (1. - src) * f64::from(pixel[3]) / 255.;
                let out = dest + if clear && !self.opaque { 0. } else { src };
                let byte = (out * 255.).round() as u8;
                if byte == 0 {
                    pixel.fill(0);
                    continue;
                }
                for i in 0..3 {
                    pixel[i] = ((src * f64::from(color[i]) + dest * f64::from(pixel[i])) / out)
                        .round() as u8;
                }
                pixel[3] = byte;
            }
        }
    }

    // RGBA8, no interlace, filter 0. Stream scanlines to zlib instead of
    // allocating a second image or materializing an untouched bitmap.
    fn png(&self, width: usize, height: usize) -> std::io::Result<Vec<u8>> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut header = [0u8; 13];
        header[..4].copy_from_slice(&(width as u32).to_be_bytes());
        header[4..8].copy_from_slice(&(height as u32).to_be_bytes());
        header[8..10].copy_from_slice(&[8, 6]);
        chunk(&mut bytes, b"IHDR", &header);
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
        let stride = width * 4;
        let blank = self.pixels.is_empty().then(|| self.blank().repeat(width));
        for y in 0..height {
            encoder.write_all(&[0])?;
            let line = blank
                .as_deref()
                .unwrap_or_else(|| &self.pixels[y * stride..(y + 1) * stride]);
            encoder.write_all(line)?;
        }
        chunk(&mut bytes, b"IDAT", &encoder.finish()?);
        chunk(&mut bytes, b"IEND", &[]);
        Ok(bytes)
    }
}
fn chunk(out: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(name);
    out.extend_from_slice(data);
    out.extend_from_slice(&crc32fast::hash(&out[start..]).to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{Document, LiveNode};
    use flate2::read::ZlibDecoder;
    use std::io::Read;

    #[test]
    fn export_saves_clipped_pixels_and_resize_discards_them() {
        let mut tree = Tree::default();
        let doc = tree.new_document(Document::default());
        let node = tree.allocate(LiveNode::new(doc, 1, "canvas", ""));
        tree.set_attr(node, "width", Some("3"));
        tree.set_attr(node, "height", Some("1"));
        tree.create_canvas_context(node, true);
        let blank = tree.canvas_data_url(node);
        assert_eq!(tree.external_bytes(), 0);
        tree.canvas_fill_style(node, "red", None).unwrap();
        tree.canvas_rect(node, false, [4., 1., -5., -1.]);
        let bitmap = tree.external_bytes();
        assert!(bitmap >= 12);
        tree.canvas_rect(node, true, [1., 0., 1., 1.]);
        tree.canvas_surface(node).unwrap().set_global_alpha(0.5);
        tree.canvas_fill_style(node, "blue", None).unwrap();
        tree.canvas_rect(node, false, [2., 0., 1., 1.]);
        let url = tree.canvas_data_url(node);
        let png = STANDARD
            .decode(url.strip_prefix("data:image/png;base64,").unwrap())
            .unwrap();
        let start = png.windows(4).position(|v| v == b"IDAT").unwrap() + 4;
        let mut row = vec![];
        ZlibDecoder::new(&png[start..])
            .read_to_end(&mut row)
            .unwrap();
        assert_eq!(row, [0, 255, 0, 0, 255, 0, 0, 0, 0, 128, 0, 128, 255]);
        assert_eq!(tree.external_bytes(), bitmap);
        tree.canvas_save(node);
        assert!(tree.external_bytes() > bitmap);
        tree.set_attr(node, "width", Some("3"));
        assert_eq!(tree.external_bytes(), 0);
        assert_eq!(tree.canvas_data_url(node), blank);
        tree.canvas_rect(node, false, [0., 0., 1., 1.]);
        assert_eq!(tree.external_bytes(), bitmap);
        tree.release_root(node);
        assert_eq!(tree.external_bytes(), 0);
        assert!(tree.canvas_surface(node).is_none());
    }
}
