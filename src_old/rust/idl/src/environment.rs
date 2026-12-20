//! Ordinary settings belong to a Browser/Profile, never to the shared binding plan.
use crate::view::Fixed;
use crate::{
    Member,
    view::{CallTarget, Kind},
};
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value};

// The IDL fixed-value tag is checked against the actual exposed member, including
// for profiles whose environment omits a conditional member (e.g. deviceMemory).
#[derive(Clone, Copy)]
enum Field {
    Text,
    Bool,
    Dimension,
    Depth,
    Concurrency,
    Memory,
    Scale,
    Languages,
    Timezone,
}
use Field::*;
struct Setting(&'static str, &'static str, &'static str, Field);
const FIELDS: &[Setting] = &[
    Setting("navigator", "user_agent", "Navigator.userAgent", Text),
    Setting("navigator", "app_version", "Navigator.appVersion", Text),
    Setting("navigator", "platform", "Navigator.platform", Text),
    Setting("navigator", "vendor", "Navigator.vendor", Text),
    Setting("navigator", "webdriver", "Navigator.webdriver", Bool),
    Setting("navigator", "on_line", "Navigator.onLine", Bool),
    Setting(
        "device",
        "hardware_concurrency",
        "Navigator.hardwareConcurrency",
        Concurrency,
    ),
    Setting("device", "device_memory", "Navigator.deviceMemory", Memory),
    Setting(
        "device",
        "max_touch_points",
        "Navigator.maxTouchPoints",
        Dimension,
    ),
    Setting("locale", "language", "Navigator.language", Text),
    Setting("locale", "languages", "Navigator.languages", Languages),
    Setting("locale", "timezone", "", Timezone),
    Setting("viewport", "width", "Window.innerWidth", Dimension),
    Setting("viewport", "height", "Window.innerHeight", Dimension),
    Setting("viewport", "outer_width", "Window.outerWidth", Dimension),
    Setting("viewport", "outer_height", "Window.outerHeight", Dimension),
    Setting(
        "viewport",
        "device_scale_factor",
        "Window.devicePixelRatio",
        Scale,
    ),
    Setting("screen", "width", "Screen.width", Dimension),
    Setting("screen", "height", "Screen.height", Dimension),
    Setting("screen", "avail_width", "Screen.availWidth", Dimension),
    Setting("screen", "avail_height", "Screen.availHeight", Dimension),
    Setting("screen", "color_depth", "Screen.colorDepth", Depth),
    Setting("screen", "pixel_depth", "Screen.pixelDepth", Depth),
];
impl Field {
    fn accepts(self, v: &Value) -> bool {
        match self {
            Text | Timezone => v.is_string(),
            Bool => v.is_boolean(),
            Dimension => v.as_u64().is_some_and(|n| n <= i32::MAX as u64),
            Depth => v.as_u64().is_some_and(|n| n <= u32::MAX as u64),
            Concurrency => v
                .as_u64()
                .is_some_and(|n| (1..=9_007_199_254_740_991).contains(&n)),
            Memory => v
                .as_f64()
                .is_some_and(|n| (n as f32).is_finite() && n as f32 > 0.0),
            Scale => v.as_f64().is_some_and(|n| n > 0.0),
            Languages => v.as_array().is_some_and(|a| {
                !a.is_empty() && a.iter().all(|s| s.as_str().is_some_and(|s| !s.is_empty()))
            }),
        }
    }
    fn tag(self) -> Fixed {
        match self {
            Text => Fixed::String,
            Bool => Fixed::Boolean,
            Dimension => Fixed::Int,
            Depth => Fixed::Uint,
            Concurrency => Fixed::SafeUint,
            Memory | Scale => Fixed::Number,
            Languages => Fixed::Strings,
            Timezone => Fixed::None,
        }
    }
}

pub(crate) fn validate(settings: &Map<String, Value>) -> Result<()> {
    for (group, values) in settings {
        ensure!(
            FIELDS.iter().any(|s| s.0 == group),
            "unknown settings group {group}"
        );
        for (key, value) in values.as_object().context("invalid settings group")? {
            ensure!(
                FIELDS
                    .iter()
                    .any(|s| s.0 == group && s.1 == key && s.3.accepts(value)),
                "invalid setting {group}.{key}"
            );
        }
    }
    Ok(())
}

use crate::ResolvedPlan;
use std::{ffi::CString, sync::Arc};

pub(crate) struct EnvironmentPatch(Map<String, Value>);
impl EnvironmentPatch {
    pub(crate) fn new(
        mut patch: Map<String, Value>,
        settings: &Map<String, Value>,
    ) -> Result<Self> {
        validate(&patch)?;
        if let Some(locale) = patch.get_mut("locale").and_then(Value::as_object_mut) {
            ensure!(
                !locale.contains_key("timezone")
                    || locale.get("timezone")
                        == settings.get("locale").and_then(|v| v.get("timezone")),
                "per-profile Intl timezone is not supported"
            );
            match (locale.get("language"), locale.get("languages")) {
                (Some(a), Some(b)) => {
                    ensure!(a == &b[0], "locale.language must match the first language")
                }
                (Some(a), None) => {
                    locale.insert("languages".into(), Value::Array(vec![a.clone()]));
                }
                (None, Some(b)) => {
                    locale.insert("language".into(), b[0].clone());
                }
                _ => {}
            }
        }
        patch.retain(|group, fields| {
            fields
                .as_object_mut()
                .unwrap()
                .retain(|key, value| settings.get(group).and_then(|v| v.get(key)) != Some(value));
            !fields.as_object().unwrap().is_empty()
        });
        Ok(Self(patch))
    }
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(crate) fn apply(self, settings: &mut Map<String, Value>) {
        for (group, values) in self.0 {
            let Value::Object(fields) = values else {
                unreachable!()
            };
            settings
                .entry(group)
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
                .unwrap()
                .extend(fields);
        }
    }
}

/// Immutable effective values and their stable ABI buffers. No session state.
pub struct Environment {
    settings: Map<String, Value>,
    json: std::sync::OnceLock<String>,
    pub user_agent: CString,
    pub accept_language: CString,
    values: Vec<(u32, CString, Option<&'static std::ffi::CStr>)>,
}
impl Environment {
    pub fn extension_values(&self) -> &[(u32, CString, Option<&'static std::ffi::CStr>)] {
        &self.values
    }
    pub(super) fn settings(&self) -> &Map<String, Value> {
        &self.settings
    }
    pub fn json(&self) -> &str {
        self.json.get_or_init(|| {
            serde_json::to_string(&self.settings).expect("validated JSON environment")
        })
    }
    pub(crate) fn build(settings: Map<String, Value>, plan: &ResolvedPlan) -> Result<Arc<Self>> {
        let mut values = Vec::with_capacity(plan.setting_ids.len());
        for &(index, id) in &plan.setting_ids {
            let Setting(group, key, _, field) = FIELDS[index];
            let Some(v) = settings.get(group).and_then(|v| v.get(key)) else {
                continue;
            };
            let encoded = if matches!(field, Memory) {
                serde_json::to_string(&(v.as_f64().unwrap() as f32 as f64))?
            } else {
                serde_json::to_string(v)?
            };
            // Default replaced-element viewport until iframe sizing is supplied by layout.
            let child = match (group, key) {
                ("viewport", "width") => Some(c"300"),
                ("viewport", "height") => Some(c"150"),
                _ => None,
            };
            values.push((id, CString::new(encoded)?, child));
        }
        let user_agent = settings
            .get("navigator")
            .and_then(|v| v.get("user_agent"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        ensure!(
            user_agent.bytes().all(|c| (32..=126).contains(&c)),
            "invalid HTTP user agent"
        );
        let accept_language = language_header(&settings)?;
        Ok(Arc::new(Self {
            user_agent: CString::new(user_agent)?,
            accept_language: CString::new(accept_language)?,
            json: Default::default(),
            settings,
            values,
        }))
    }
}

fn language_header(settings: &Map<String, Value>) -> Result<String> {
    let mut languages = Vec::new();
    let mut seen = std::collections::HashSet::new();
    if let Some(tags) = settings
        .get("locale")
        .and_then(|v| v.get("languages"))
        .and_then(Value::as_array)
    {
        for (index, tag) in tags.iter().enumerate() {
            let tag = tag.as_str().unwrap_or_default();
            ensure!(
                    tag.split('-')
                        .all(|part| !part.is_empty()
                            && part.bytes().all(|b| b.is_ascii_alphanumeric())),
                    "invalid HTTP language tag"
                );
            if seen.insert(tag.to_ascii_lowercase()) {
                languages.push(tag);
            }
            // Chromium HttpUtil::ExpandLanguageList adds a fallback after each family.
            let base = tag.split('-').next().unwrap();
            let next = tags
                .get(index + 1)
                .and_then(Value::as_str)
                .and_then(|s| s.split('-').next());
            if base.len() > 1
                && !next.is_some_and(|s| s.eq_ignore_ascii_case(base))
                && seen.insert(base.to_ascii_lowercase())
            {
                languages.push(base);
            }
        }
    }
    Ok(languages
        .iter()
        .enumerate()
        .map(|(i, tag)| {
            if i == 0 {
                tag.to_string()
            } else {
                format!("{tag};q=0.{}", 10 - i.min(9))
            }
        })
        .collect::<Vec<_>>()
        .join(","))
}

// Resolve while the linker still has the names, before they become ABI offsets.
pub(crate) fn lookup(owner: &str, key: &str) -> Option<usize> {
    if !matches!(owner, "Navigator" | "Screen" | "Window") {
        return None;
    }
    FIELDS
        .iter()
        .position(|s| s.2.split_once('.') == Some((owner, key)))
}

pub(crate) fn check_member(index: usize, row: &Member) -> Result<()> {
    let setting = &FIELDS[index];
    ensure!(
        row.kind == Kind::Attribute
            && row.target == CallTarget::Policy
            && row.fixed == setting.3.tag(),
        "incompatible environment getter {}",
        setting.2
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn profile_snapshot_identity() -> Result<()> {
    // This config shares the same cached 154 plan as the last-lease assertion.
    let _guard = crate::tests::PLAN_TEST.lock().unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let config = crate::BrowserConfig::load(
        &root.join("idls/154.0.8030.0.zip"),
        &root.join("envs/154.0.8030.0.json"),
    )?;
    let original = config.profile(None)?;
    assert!(Arc::ptr_eq(&original, &config.environment));
    assert!(Arc::ptr_eq(&original, &config.profile(Some("{}"))?));
    let other = config.profile(Some(r#"{"screen":{"width":12345}}"#))?;
    assert!(!Arc::ptr_eq(&original, &other));
    assert_eq!(other.settings["screen"]["width"], 12345);
    assert_ne!(original.settings["screen"]["width"], 12345);
    Ok(())
}
