//! Resolve one document in DOM order. Selector caches and borrowed declarations
//! never outlive this flush. Custom properties inherit after substitution.
use super::super::{arena::LiveNode, selector::Matcher};
use super::{
    NodeId, Properties, Tree, Viewport,
    cssom::{self, Entry, INITIAL},
    values::{self, Units, px},
};
use cssparser::{ParseError, Parser, Token};
use std::collections::HashMap;

fn defaults(node: &LiveNode, parent: &Properties) -> Properties {
    let mut style = INITIAL.clone();
    for (name, value) in parent {
        if inherits(name) {
            style.insert(name.clone(), value.clone());
        }
    }
    let tag = node.name.as_str();
    let display = if node.attr("hidden").is_some() {
        "none"
    } else {
        match tag {
            "script" | "style" | "base" | "head" | "template" | "meta" | "link" | "noscript"
            | "title" | "datalist" => "none",
            "html" | "body" | "div" | "section" | "main" | "article" | "p" | "ul" | "ol"
            | "header" | "footer" | "address" | "aside" | "blockquote" | "fieldset" | "figure"
            | "figcaption" | "form" | "menu" | "nav" | "pre" | "hr" | "dl" | "dt" | "dd"
            | "details" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "block",
            "input"
                if node
                    .attr("type")
                    .is_some_and(|t| t.eq_ignore_ascii_case("hidden")) =>
            {
                "none"
            }
            "input" | "button" | "textarea" | "select" => "inline-block",
            "li" => "list-item",
            "table" => "table",
            "td" | "th" => "table-cell",
            "tr" => "table-row",
            _ => "inline",
        }
    };
    style.insert("display".into(), display.into());
    if tag == "body" {
        for side in ["top", "right", "bottom", "left"] {
            style.insert(format!("margin-{side}"), "8px".into());
        }
    }
    if matches!(tag, "p" | "ul" | "ol" | "pre" | "blockquote") {
        for side in ["top", "bottom"] {
            style.insert(format!("margin-{side}"), "1em".into());
        }
    }
    if matches!(
        tag,
        "strong" | "b" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
    ) {
        style.insert("font-weight".into(), "700".into());
    }
    if tag == "pre" {
        style.insert("white-space".into(), "pre".into());
    }
    if tag == "iframe" {
        for side in ["top", "right", "bottom", "left"] {
            style.insert(format!("border-{side}-width"), "2px".into());
            style.insert(format!("border-{side}-style"), "inset".into());
        }
    }
    if matches!(tag, "img" | "iframe" | "canvas" | "video" | "svg") {
        for attr in ["width", "height"] {
            if let Some(size) = node.attr(attr).map(str::trim)
                && let Ok(n) = size.trim_end_matches('%').parse::<f32>()
                && n.is_finite()
                && n >= 0.0
            {
                style.insert(
                    attr.into(),
                    if size.ends_with('%') {
                        size.into()
                    } else {
                        px(n)
                    },
                );
            }
        }
    }
    style
}
fn inherits(name: &str) -> bool {
    name.starts_with("--")
        || matches!(
            name,
            "font-family"
                | "font-size"
                | "font-weight"
                | "font-style"
                | "color"
                | "line-height"
                | "white-space"
                | "visibility"
                | "text-align"
                | "letter-spacing"
                | "word-spacing"
                | "direction"
        )
}

/// The argument delimiter is a CSS token, not a byte in a quoted string or a
/// nested function. Bound expansion as well as depth for doubling var chains.
struct Variables<'a> {
    raw: &'a Properties,
    resolving: Vec<String>,
    cache: HashMap<String, Option<String>>,
    remaining: usize,
}
impl Variables<'_> {
    fn resolve(&mut self, key: &str, depth: u32) -> Option<String> {
        if let Some(value) = self.cache.get(key) {
            return value.clone();
        }
        if let Some(pos) = self.resolving.iter().position(|k| k == key) {
            for k in &self.resolving[pos..] {
                self.cache.insert(k.clone(), None);
            }
            return None;
        }
        if depth >= 32 {
            return None;
        }
        let source = self.raw.get(key)?;
        self.resolving.push(key.into());
        let value = self.substitute(source, depth);
        self.resolving.pop();
        self.cache.entry(key.into()).or_insert(value).clone()
    }
    fn substitute(&mut self, source: &str, depth: u32) -> Option<String> {
        if !source.contains("var(") {
            return Some(source.into());
        }
        self.tokens(&mut Parser::new(source), depth)
            .ok()
            .map(|s| s.trim().into())
    }
    fn tokens(&mut self, input: &mut Parser<'_>, depth: u32) -> Result<String, ParseError<()>> {
        if depth >= 32 {
            return Err(ParseError::custom(()));
        }
        let mut output = String::new();
        let mut start = input.position();
        loop {
            let before = input.position();
            let Ok(token) = input.next_including_whitespace_and_comments() else {
                break;
            };
            let var = match token {
                Token::Function(name) => name.eq_ignore_ascii_case("var"),
                Token::ParenthesisBlock => false,
                _ => continue,
            };
            if var {
                output.push_str(input.slice(start..before));
                let value = input.parse_nested_block(|args| {
                    let name = args.expect_ident_cloned()?;
                    if !name.starts_with("--") {
                        return Err(ParseError::custom(()));
                    }
                    if let Some(value) = self.resolve(&name, depth + 1) {
                        if !args.is_exhausted() {
                            args.expect_comma()?;
                            args.expect_no_error_token()?;
                        }
                        Ok(value)
                    } else {
                        args.expect_comma()?;
                        self.tokens(args, depth + 1)
                    }
                })?;
                self.remaining = self
                    .remaining
                    .checked_sub(value.len())
                    .ok_or_else(|| ParseError::custom(()))?;
                output.push_str(&value);
            } else {
                output.push_str(input.slice_from(start));
                output
                    .push_str(&input.parse_nested_block(|nested| self.tokens(nested, depth + 1))?);
                output.push(')');
            }
            start = input.position();
        }
        output.push_str(input.slice_from(start));
        Ok(output)
    }
}

fn specified(
    defaults: &mut Properties,
    parent: &Properties,
    winners: HashMap<&str, (u32, &Entry)>,
) {
    for (&name, (_, entry)) in &winners {
        if name.starts_with("--") {
            match entry.value.as_str() {
                "initial" => {
                    defaults.remove(name);
                }
                "inherit" | "unset" | "revert" => {}
                v => {
                    defaults.insert(name.into(), v.into());
                }
            }
        }
    }
    let mut vars = Variables {
        raw: defaults,
        resolving: vec![],
        cache: HashMap::new(),
        remaining: 1 << 20,
    };
    let mut updates = Properties::new();
    for (name, (_, entry)) in winners {
        if name.starts_with("--") {
            vars.resolve(name, 0);
            continue;
        }
        let resolved = if entry.value.contains("var(") {
            vars.substitute(&entry.value, 0)
                .and_then(|v| cssom::expand(entry.pending.as_deref().unwrap_or(name), &v, false))
                .and_then(|entries| entries.into_iter().find(|e| e.name == name))
                .map(|e| e.value)
        } else {
            Some(entry.value.clone())
        };
        let value = match resolved.as_deref().unwrap_or("unset") {
            "revert" => continue,
            "inherit" => parent.get(name).unwrap_or(&INITIAL[name]).clone(),
            "unset" if inherits(name) => parent.get(name).unwrap_or(&INITIAL[name]).clone(),
            "initial" | "unset" => INITIAL[name].clone(),
            value => value.to_owned(),
        };
        updates.insert(name.into(), value);
    }
    for (key, value) in vars.cache {
        if let Some(value) = value {
            updates.insert(key, value);
        } else {
            defaults.remove(&key);
        }
    }
    defaults.append(&mut updates);
}

fn resolve(
    style: &mut Properties,
    parent: &Properties,
    viewport: Viewport,
    root: Option<f32>,
) -> f32 {
    let base = values::resolve_length(&parent["font-size"], 16.0).unwrap_or(16.0);
    let mut units = Units {
        font: base,
        root: root.unwrap_or(16.0),
        viewport,
    };
    let size = match style["font-size"].as_str() {
        "larger" => base * 1.2,
        "smaller" => base / 1.2,
        "medium" => 16.,
        "small" => 13.,
        "large" => 18.,
        s => units.resolve(s, base).unwrap_or(base).max(0.0),
    };
    units.font = size;
    units.root = root.unwrap_or(size);
    style.insert("font-size".into(), px(size));
    let color = values::color(&style["color"]).unwrap_or_else(|| parent["color"].clone());
    let collapse = matches!(
        parent["display"].as_str(),
        "flex" | "inline-flex" | "grid" | "inline-grid"
    ) || matches!(style["position"].as_str(), "absolute" | "fixed")
        || style["float"] != "none";
    for (name, value) in style.iter_mut() {
        if name.starts_with("--") {
            continue;
        }
        let v = value.as_str();
        *value = match name.as_str() {
            "display" if collapse => match v {
                "inline" | "inline-block" => "block".into(),
                "inline-flex" => "flex".into(),
                "inline-grid" => "grid".into(),
                _ => continue,
            },
            "color" => color.clone(),
            "font-weight" => match v {
                "normal" => "400".into(),
                "bold" => "700".into(),
                _ => continue,
            },
            "line-height" if v != "normal" && v.parse::<f32>().is_err() => {
                px(units.resolve(v, size).unwrap_or(size))
            }
            "opacity" => v
                .trim_end_matches('%')
                .parse::<f32>()
                .map(|n| if v.ends_with('%') { n / 100. } else { n })
                .unwrap_or(1.)
                .clamp(0., 1.)
                .to_string(),
            _ if name.ends_with("-color") => values::color(v).unwrap_or_else(|| color.clone()),
            _ if cssom::is_length(name) => match v {
                "thin" => "1px".into(),
                "medium" => "3px".into(),
                "thick" => "5px".into(),
                _ => {
                    if let Some(length) = units.compute(v) {
                        length
                    } else {
                        continue;
                    }
                }
            },
            _ => continue,
        };
    }
    for side in ["top", "right", "bottom", "left"] {
        if matches!(
            style[&format!("border-{side}-style")].as_str(),
            "none" | "hidden"
        ) {
            style.insert(format!("border-{side}-width"), "0px".into());
        }
    }
    size
}

pub(super) fn compute(
    tree: &Tree,
    document: NodeId,
    viewport: Viewport,
) -> HashMap<NodeId, Properties> {
    let rules: Vec<_> = tree
        .style_nodes(document)
        .filter(|&id| tree.media_matches(id, viewport))
        .flat_map(|id| tree.style_rules(id))
        .collect();
    let rules: Vec<_> = rules.iter().map(|r| r.read()).collect();
    let mut matcher = Matcher::default();
    let mut result = HashMap::<NodeId, Properties>::new();
    let mut root = None;
    for id in tree.subtree(document).filter(|&id| tree[id].kind == 1) {
        let node = &tree[id];
        let parent = node.parent.and_then(|n| result.get(&n)).unwrap_or(&INITIAL);
        let inline = node.inline_style();
        let matched = rules.iter().filter_map(|rule| {
            Some((
                rule.selector.specificity(tree, id, &mut matcher)?,
                &rule.declaration,
            ))
        });
        let mut winners = HashMap::new();
        for (score, block) in matched.chain(inline.map(|decl| (u32::MAX, decl))) {
            for entry in &block.0 {
                let winner = winners.entry(entry.name.as_str()).or_insert((score, entry));
                if (entry.important, score) >= (winner.1.important, winner.0) {
                    *winner = (score, entry);
                }
            }
        }
        let mut style = defaults(node, parent);
        if !winners.is_empty() {
            specified(&mut style, parent, winners);
        }
        let font = resolve(&mut style, parent, viewport, root);
        root.get_or_insert(font);
        result.insert(id, style);
    }
    // A unitless line-height inherits as a multiplier, not as the parent's used height.
    for style in result.values_mut() {
        if let Ok(factor) = style["line-height"].parse::<f32>()
            && let Some(font) = values::resolve_length(&style["font-size"], 16.0)
        {
            style.insert("line-height".into(), px(factor * font));
        }
    }
    result
}
