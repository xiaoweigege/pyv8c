//! Both style attributes and stylesheet declaration blocks use CSS Syntax's
//! recovery rules. The ordered longhand list also backs CSSOM item()/length.
use super::super::selector::StyleSelector;
use super::Properties;
use crate::tree::DomRules;
use cssparser::{
    AtRuleParser, CowRcStr, DeclarationParser, Delimiter, ParseError, Parser, ParserState,
    QualifiedRuleParser, RuleBodyItemParser, RuleBodyParser, StyleSheetParser, parse_important,
};

mod properties;
mod shorthand;
use properties::{GROUPS, css_name, group};
pub(super) use properties::{INITIAL, is_length, names, property};
pub(super) use shorthand::expand;
use shorthand::join;

pub(super) struct Rule {
    pub selector: StyleSelector,
    pub(super) source: String,
    pub declaration: Declaration,
}
struct Rules;
impl AtRuleParser<'_> for Rules {
    type Prelude = ();
    type AtRule = Rule;
    type Error = ();
}
impl QualifiedRuleParser<'_> for Rules {
    type Prelude = (StyleSelector, String);
    type QualifiedRule = Rule;
    type Error = ();
    fn parse_prelude(&mut self, input: &mut Parser<'_>) -> Result<Self::Prelude, ParseError<()>> {
        let start = input.position();
        input.expect_no_error_token()?;
        let source = input.slice_from(start).trim();
        Ok((
            StyleSelector::parse(source).ok_or_else(|| ParseError::custom(()))?,
            source.into(),
        ))
    }
    fn parse_block(
        &mut self,
        (selector, source): Self::Prelude,
        _: &ParserState,
        input: &mut Parser<'_>,
    ) -> Result<Rule, ParseError<()>> {
        Ok(Rule {
            selector,
            source,
            declaration: Declaration::read(input),
        })
    }
}
pub(super) fn sheet(source: &str) -> Vec<Rule> {
    StyleSheetParser::new(&mut Parser::new(source), &mut Rules)
        .flatten()
        .collect()
}
impl Rule {
    pub(super) fn serialize(&self, rules: DomRules) -> String {
        let body = self.declaration.serialize(rules);
        if body.is_empty() {
            format!("{} {{ }}", self.source)
        } else {
            format!("{} {{ {body} }}", self.source)
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Entry {
    pub name: String,
    pub value: String,
    pub important: bool,
    // Pending substitution is a shorthand until var() has been resolved.
    pub pending: Option<String>,
}
struct Declarations;
impl AtRuleParser<'_> for Declarations {
    type Prelude = ();
    type AtRule = Vec<Entry>;
    type Error = ();
}
impl QualifiedRuleParser<'_> for Declarations {
    type Prelude = ();
    type QualifiedRule = Vec<Entry>;
    type Error = ();
}
impl RuleBodyItemParser<'_, Vec<Entry>, ()> for Declarations {
    fn parse_declarations(&self) -> bool {
        true
    }
    fn parse_qualified(&self) -> bool {
        false
    }
}
impl<'i> DeclarationParser<'i> for Declarations {
    type Declaration = Vec<Entry>;
    type Error = ();
    fn parse_value(
        &mut self,
        name: CowRcStr<'i>,
        input: &mut Parser<'i>,
        _: &ParserState,
    ) -> Result<Vec<Entry>, ParseError<()>> {
        let key = css_name(&name).ok_or_else(|| ParseError::custom(()))?;
        let start = input.position();
        input.parse_until_before(Delimiter::Bang, |p| {
            p.expect_no_error_token().map_err(ParseError::<()>::from)
        })?;
        let value = input.slice_from(start).trim();
        let important = input.try_parse(parse_important).is_ok();
        expand(&key, value, important).ok_or_else(|| ParseError::custom(()))
    }
}

pub(super) fn computed(properties: &Properties, name: &str) -> String {
    let Some(name) = css_name(name) else {
        return String::new();
    };
    if let Some(keys) = group(&name) {
        join(
            &name,
            keys.split_ascii_whitespace()
                .map(|k| properties.get(k).map_or("", String::as_str))
                .collect(),
            false,
        )
    } else {
        properties.get(&name).cloned().unwrap_or_default()
    }
}

#[derive(Default, Clone)]
pub(super) struct Declaration(pub Vec<Entry>);
impl Declaration {
    pub(super) fn parse(text: &str) -> Self {
        Self::read(&mut Parser::new(text))
    }
    fn read(input: &mut Parser<'_>) -> Self {
        let mut result = Self::default();
        for entry in RuleBodyParser::new(input, &mut Declarations)
            .flatten()
            .flatten()
        {
            if let Some(i) = result.0.iter().position(|v| v.name == entry.name) {
                if result.0[i].important && !entry.important {
                    continue;
                }
                result.0.remove(i);
            }
            result.0.push(entry);
        }
        result.0.sort_by_key(|e| e.important);
        result
    }
    fn read_property(&self, key: &str, rules: DomRules) -> Option<(String, bool)> {
        let mut values = Vec::new();
        let mut priority = None;
        let mut pending = false;
        for k in group(key).unwrap_or(key).split_ascii_whitespace() {
            let entry = self.0.iter().find(|e| e.name == k)?;
            if priority
                .replace(entry.important)
                .is_some_and(|p| p != entry.important)
            {
                return None;
            }
            if let Some(source) = &entry.pending {
                if source != key || (!values.is_empty() && !pending) {
                    return None;
                }
                pending = true;
            } else if pending {
                return None;
            }
            values.push(entry.value.as_str());
        }
        let value = if pending {
            values[0].to_owned()
        } else {
            join(key, values, rules.compact_default_border)
        };
        Some((value, priority?))
    }
    pub(super) fn get(&self, key: &str, rules: DomRules) -> String {
        css_name(key)
            .and_then(|k| self.read_property(&k, rules))
            .map(|p| p.0)
            .unwrap_or_default()
    }
    pub(super) fn priority(&self, key: &str, rules: DomRules) -> String {
        if css_name(key)
            .and_then(|k| self.read_property(&k, rules))
            .is_some_and(|p| p.1)
        {
            "important".into()
        } else {
            String::new()
        }
    }
    pub(super) fn set(&mut self, key: &str, value: &str, priority: &str) -> bool {
        let Some(key) = css_name(key) else {
            return false;
        };
        if value.is_empty() {
            return self.remove(&key);
        }
        if !priority.is_empty() && !priority.eq_ignore_ascii_case("important") {
            return false;
        }
        let Some(entries) = expand(&key, value.trim(), !priority.is_empty()) else {
            return false;
        };
        let mut changed = false;
        for entry in entries {
            if let Some(existing) = self.0.iter_mut().find(|v| v.name == entry.name) {
                changed |= *existing != entry;
                *existing = entry;
            } else {
                self.0.push(entry);
                changed = true;
            }
        }
        changed
    }
    pub(super) fn remove(&mut self, key: &str) -> bool {
        let Some(key) = css_name(key) else {
            return false;
        };
        let len = self.0.len();
        let keys = group(&key).unwrap_or(&key);
        self.0
            .retain(|e| !keys.split_ascii_whitespace().any(|k| e.name == k));
        self.0.len() != len
    }
    pub(super) fn serialize(&self, rules: DomRules) -> String {
        self.serialize_block(false, rules)
    }
    /// A partially overridden pending shorthand has no CSSOM value for its
    /// individual longhands. The DOM source also needs to survive reparsing.
    pub(super) fn source(&self, rules: DomRules) -> String {
        self.serialize_block(true, rules)
    }
    fn serialize_block(&self, source: bool, rules: DomRules) -> String {
        let mut written = Vec::new();
        let mut output = String::new();
        if source {
            // Emit a pending shorthand before its overriding longhands. A
            // removed longhand must not be reintroduced when reparsing.
            for entry in &self.0 {
                let Some(group_name) = entry.pending.as_deref() else {
                    continue;
                };
                if written.contains(&group_name) || self.read_property(group_name, rules).is_some()
                {
                    continue;
                }
                let Some(keys) = group(group_name) else {
                    continue;
                };
                if !keys
                    .split_ascii_whitespace()
                    .all(|key| self.0.iter().any(|e| e.name == key))
                {
                    continue;
                }
                written.push(group_name);
                write(&mut output, group_name, &entry.value, entry.important);
            }
        }
        for e in &self.0 {
            if e.pending
                .as_ref()
                .is_some_and(|group| written.contains(&group.as_str()))
            {
                continue;
            }
            let key = e.name.as_str();
            if written.contains(&key) {
                continue;
            }
            let shorthand = GROUPS.iter().find_map(|&(group, keys)| {
                if !keys.split_ascii_whitespace().any(|k| k == key)
                    || keys.split_ascii_whitespace().any(|k| written.contains(&k))
                {
                    return None;
                }
                let (value, _) = self.read_property(group, rules)?;
                if value.is_empty() {
                    return None;
                }
                written.extend(keys.split_ascii_whitespace());
                Some((group, value))
            });
            if let Some((name, value)) = shorthand {
                write(&mut output, name, &value, e.important);
            } else {
                write(
                    &mut output,
                    key,
                    if e.pending.is_some() && !source {
                        ""
                    } else {
                        &e.value
                    },
                    e.important,
                );
            }
        }
        output
    }
}

fn write(output: &mut String, name: &str, value: &str, important: bool) {
    if !output.is_empty() {
        output.push(' ');
    }
    output.push_str(name);
    output.push_str(": ");
    output.push_str(value);
    if important {
        output.push_str(" !important");
    }
    output.push(';');
}
