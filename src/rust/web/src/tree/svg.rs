//! Detached SVG values and object bounding boxes in SVG user coordinates.
//! A getBBox() result is mutable and has no write-through link to the node.
use super::{LiveNode, NodeId, Tree, affine::Matrix, create::SVG, style::Viewport};
use crate::Object;

#[derive(Clone, Copy, Default)]
pub struct Point([f32; 2]);

#[derive(Clone, Copy, Default)]
pub struct Rect([f32; 4]);

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Transform(Matrix<f64>);

impl Point {
    pub fn object(self) -> Object {
        Object::new("SVGPoint", None, self)
    }

    pub fn read(object: &Object) -> Option<Self> {
        object.data.downcast_ref::<Self>().copied()
    }
}

impl Rect {
    pub fn object(self) -> Object {
        Object::new("SVGRect", None, self)
    }

    fn union(self, other: Self) -> Self {
        let Self([x, y, w, h]) = self;
        let Self([u, v, a, b]) = other;
        let left = x.min(u);
        let top = y.min(v);
        Self([
            left,
            top,
            (x + w).max(u + a) - left,
            (y + h).max(v + b) - top,
        ])
    }
}

/// Scalar fields on points and rectangles are IDL floats. Only the six
/// matrix components retain the full precision of a JavaScript Number.
pub fn scalar(object: &mut Object, key: &str, write: Option<f64>) -> Option<f64> {
    let n = match key {
        "a" | "x" => 0,
        "b" | "y" => 1,
        "c" | "width" => 2,
        "d" | "height" => 3,
        "e" => 4,
        "f" => 5,
        _ => return None,
    };
    if let Some(matrix) = object.data.downcast_mut::<Transform>() {
        let Matrix(components) = &mut matrix.0;
        if let Some(value) = write {
            components[n] = value;
        }
        return Some(components[n]);
    }
    let field = match object.interface() {
        "SVGPoint" => object.data.downcast_mut::<Point>()?.0.get_mut(n)?,
        "SVGRect" => object.data.downcast_mut::<Rect>()?.0.get_mut(n)?,
        _ => return None,
    };
    if let Some(value) = write {
        *field = value as f32;
    }
    Some((*field).into())
}

impl Transform {
    pub fn object(self) -> Object {
        Object::new("SVGMatrix", None, self)
    }

    pub fn read(object: &Object) -> Option<Self> {
        object.data.downcast_ref::<Self>().copied()
    }

    pub fn apply(self, Point([x, y]): Point) -> Point {
        let Matrix([a, b, c, d, e, f]) = self.0;
        let (x, y) = (f64::from(x), f64::from(y));
        let clamp = |n: f64| n.clamp(f32::MIN.into(), f32::MAX.into()) as f32;
        Point([clamp(a * x + c * y + e), clamp(b * x + d * y + f)])
    }

    pub fn multiply(self, other: Self) -> Self {
        Self(self.0.concat(other.0))
    }

    pub fn inverse(self) -> Option<Self> {
        let Matrix([a, b, c, d, e, f]) = self.0;
        let det = a * d - b * c;
        det.is_normal().then(|| {
            Self(Matrix([
                d / det,
                -b / det,
                -c / det,
                a / det,
                (c * f - d * e) / det,
                (b * e - a * f) / det,
            ]))
        })
    }

    pub fn translate(self, x: f64, y: f64) -> Self {
        Self(self.0.concat(Matrix([1., 0., 0., 1., x, y])))
    }

    pub fn scale(self, x: f64, y: f64) -> Self {
        Self(self.0.concat(Matrix([x, 0., 0., y, 0., 0.])))
    }

    pub fn rotate(self, radians: f64) -> Self {
        let (s, c) = radians.sin_cos();
        Self(self.0.concat(Matrix([c, s, -s, c, 0., 0.])))
    }

    pub fn skew(self, x: f64, y: f64) -> Self {
        Self(self.0.concat(Matrix([
            1.,
            y.to_radians().tan(),
            x.to_radians().tan(),
            1.,
            0.,
            0.,
        ])))
    }

    // Unlike CSS transforms, SVG transforms accept unitless degrees and
    // whitespace as well as commas between arguments.
    fn parse(mut text: &str) -> Option<Self> {
        let mut result = Self::default();
        while !text.trim().is_empty() {
            let (function, args) = text.split_once('(')?;
            let (args, rest) = args.split_once(')')?;
            let mut numbers = [0.; 6];
            let mut len = 0;
            for arg in args
                .split(|c: char| c == ',' || c.is_ascii_whitespace())
                .filter(|s| !s.is_empty())
            {
                let v = arg.parse::<f32>().ok()?;
                if !v.is_finite() {
                    return None;
                }
                *numbers.get_mut(len)? = f64::from(v);
                len += 1;
            }
            result = match (function.trim(), &numbers[..len]) {
                ("translate", [x]) => result.translate(*x, 0.),
                ("translate", [x, y]) => result.translate(*x, *y),
                ("scale", [x]) => result.scale(*x, *x),
                ("scale", [x, y]) => result.scale(*x, *y),
                ("rotate", [a]) => result.rotate(a.to_radians()),
                ("rotate", [a, x, y]) => result
                    .translate(*x, *y)
                    .rotate(a.to_radians())
                    .translate(-x, -y),
                ("skewX", [a]) => result.skew(*a, 0.),
                ("skewY", [a]) => result.skew(0., *a),
                ("matrix", _) if len == 6 => result.multiply(Self(Matrix(numbers))),
                _ => return None,
            };
            text = rest.trim_start().trim_start_matches(',');
        }
        Some(result)
    }
}

impl LiveNode {
    fn shape_bounds(&self, transform: Transform) -> Option<Rect> {
        let length = |key: &str| {
            let s = self.attr(key).unwrap_or("").trim();
            s.strip_suffix("px")
                .unwrap_or(s)
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite())
                .unwrap_or(0.)
        };
        let bounds = |Point([x, y]): Point, Point([u, v]): Point| {
            Rect([x.min(u), y.min(v), (x - u).abs(), (y - v).abs()])
        };
        let map = |x, y| transform.apply(Point([x, y]));
        Some(match self.name.as_str() {
            "rect" => {
                let (x, y) = (length("x"), length("y"));
                let (w, h) = (length("width"), length("height"));
                if w <= 0. || h <= 0. {
                    return None;
                }
                if transform == Transform::default() {
                    return Some(Rect([x, y, w, h]));
                }
                bounds(map(x, y), map(x + w, y + h)).union(bounds(map(x + w, y), map(x, y + h)))
            }
            "circle" => {
                let r = length("r");
                if r <= 0. {
                    return None;
                }
                let Matrix([a, b, c, d, _, _]) = transform.0;
                let Point([x, y]) = map(length("cx"), length("cy"));
                let (rx, ry) = (a.hypot(c) as f32 * r, b.hypot(d) as f32 * r);
                Rect([x - rx, y - ry, 2. * rx, 2. * ry])
            }
            "line" => bounds(
                map(length("x1"), length("y1")),
                map(length("x2"), length("y2")),
            ),
            _ => return None,
        })
    }
}

impl Tree {
    /// Use the shared layout snapshot to exclude detached and hidden shapes.
    /// The element's own transform is outside its local coordinate space.
    pub fn svg_bbox(&mut self, node: NodeId, viewport: Option<Viewport>) -> Rect {
        if !self.connected(node) {
            return Rect::default();
        }
        let mut stack = vec![(node, Transform::default())];
        let mut result: Option<Rect> = None;
        while let Some((id, transform)) = stack.pop() {
            if self[id].namespace != SVG || self.geometry(id, viewport).is_none() {
                continue;
            }
            if matches!(self[id].name.as_str(), "g" | "svg" | "a") {
                stack.extend(self[id].children.iter().map(|&child| {
                    let local = self[child]
                        .attr("transform")
                        .and_then(Transform::parse)
                        .unwrap_or_default();
                    (child, transform.multiply(local))
                }));
            } else if let Some(shape) = self[id].shape_bounds(transform) {
                result = Some(result.map_or(shape, |current| current.union(shape)));
            }
        }
        result.unwrap_or_default()
    }
}
