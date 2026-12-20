use super::css::{get, Properties};
use super::GeometryBox;

const REPLACED: &[&str] = &[
    "img", "canvas", "iframe", "video", "audio", "input", "object", "embed", "svg",
];

const VERTICAL: &[&str] = &[
    "vertical-rl", "vertical-lr", "sideways-rl", "sideways-lr",
];

#[derive(Clone, Copy)]
pub(crate) struct UsedCssSize {
    width: f32,
    height: f32,
    vertical: bool,
}

impl UsedCssSize {
    pub(crate) fn from_node(tag: &str, props: &Properties, geometry: &GeometryBox) -> Option<Self> {
        let display = get(props, "display");
        if display == "none" {
            return None;
        }
        let replaced = REPLACED.iter().any(|name| *name == tag);
        if display == "inline" && !replaced {
            return None;
        }
        let content_box = get(props, "box-sizing") != "border-box";
        let mut width = f64::from(geometry.width);
        let mut height = f64::from(geometry.height);
        if content_box {
            width -= f64::from(geometry.padding.inner.left)
                + f64::from(geometry.padding.inner.right)
                + f64::from(geometry.border.inner.left)
                + f64::from(geometry.border.inner.right);
            height -= f64::from(geometry.padding.inner.top)
                + f64::from(geometry.padding.inner.bottom)
                + f64::from(geometry.border.inner.top)
                + f64::from(geometry.border.inner.bottom);
        }
        let writing_mode = get(props, "writing-mode");
        Some(Self {
            width: width.max(0.0) as f32,
            height: height.max(0.0) as f32,
            vertical: VERTICAL.iter().any(|name| *name == writing_mode),
        })
    }

    pub(crate) fn css(&self, name: &str, significant: usize) -> Option<String> {
        let width = f64::from(self.width);
        let height = f64::from(self.height);
        let (inline, block) = if self.vertical {
            (height, width)
        } else {
            (width, height)
        };
        let value = match name {
            "width" => width,
            "height" => height,
            "inline-size" | "inlineSize" => inline,
            "block-size" | "blockSize" => block,
            _ => return None,
        };
        Some(format_px(value, significant))
    }
}

pub(crate) fn format_px(value: f64, significant: usize) -> String {
    format!("{}px", format_g(value.max(0.0), significant))
}

fn format_g(value: f64, significant: usize) -> String {
    if !value.is_finite() || value == 0.0 {
        return "0".into();
    }
    let significant = significant.max(1);
    let exp = value.abs().log10().floor() as i32;
    if exp >= significant as i32 || exp < -4 {
        let mut mantissa_exp = exp;
        let mut mantissa = value / 10f64.powi(mantissa_exp);
        let decimals = significant - 1;
        let mut text = round_decimals(mantissa, decimals);
        if let Ok(parsed) = text.parse::<f64>() {
            if parsed.abs() >= 10.0 {
                mantissa /= 10.0;
                mantissa_exp += 1;
                text = round_decimals(mantissa, decimals);
            }
        }
        let sign = if mantissa_exp < 0 { '-' } else { '+' };
        return format!("{}e{}{}", text, sign, mantissa_exp.abs());
    }
    let decimals = (significant as i32 - 1 - exp).max(0) as usize;
    round_decimals(value, decimals)
}

fn round_decimals(value: f64, decimals: usize) -> String {
    if decimals == 0 {
        return format!("{}", value.round() as i64);
    }
    let factor = 10f64.powi(decimals as i32);
    let rounded = (value * factor).round() / factor;
    trim_zeros(&format!("{:.*}", decimals, rounded))
}

fn trim_zeros(text: &str) -> String {
    if !text.contains('.') {
        return text.to_string();
    }
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-" {
        "0".into()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_g_matches_known_layout_pixels() {
        assert_eq!(format_g(100.0, 12), "100");
        assert_eq!(format_g(100.109375, 12), "100.109375");
        assert_eq!(format_g(192.015625, 6), "192.016");
        assert_eq!(format_g(0.0, 12), "0");
        assert_eq!(format_px(45.0, 12), "45px");
    }
}
