//! Property getters and selectors share these rules. Reflected attributes,
//! dirty control values and effective disabledness are distinct states.
use super::{HTML, NodeId, Tree};
use crate::{
    Action,
    exception::DomException,
    service::{Argument, Param, ResultValue},
};
use std::{borrow::Cow, collections::HashMap};

pub(super) fn signature(owner: &str, key: &str, action: Action) -> Option<&'static [Param]> {
    let input = match (owner, key) {
        ("HTMLInputElement", "checked" | "defaultChecked" | "indeterminate")
        | ("HTMLInputElement" | "HTMLTextAreaElement", "readOnly")
        | ("HTMLInputElement" | "HTMLSelectElement", "multiple")
        | ("HTMLInputElement" | "HTMLTextAreaElement" | "HTMLSelectElement", "required")
        | ("HTMLOptionElement", "selected" | "defaultSelected")
        | (
            "HTMLInputElement"
            | "HTMLTextAreaElement"
            | "HTMLSelectElement"
            | "HTMLOptionElement"
            | "HTMLOptGroupElement"
            | "HTMLFieldSetElement"
            | "HTMLButtonElement",
            "disabled",
        ) => &[Param::Boolean],
        ("HTMLInputElement" | "HTMLTextAreaElement", "value") => &[Param::NullToEmpty],
        ("HTMLInputElement" | "HTMLTextAreaElement", "placeholder")
        | ("HTMLInputElement" | "HTMLTextAreaElement" | "HTMLSelectElement", "name")
        | ("HTMLSelectElement" | "HTMLOptionElement", "value")
        | ("HTMLInputElement", "type") => &[Param::String],
        _ => return None,
    };
    match action {
        Action::Get => Some(&[]),
        Action::Set => Some(input),
        _ => None,
    }
}

fn normalize_lines(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        text.into()
    }
}

fn reflects_value(kind: &str) -> bool {
    matches!(
        kind,
        "checkbox" | "radio" | "button" | "image" | "hidden" | "submit" | "reset"
    )
}

fn input_value<'a>(kind: &str, raw: &'a str) -> Cow<'a, str> {
    match kind {
        "file" => "".into(),
        "number"
            if raw.ends_with('.')
                || raw.starts_with('+')
                || !raw.parse::<f64>().is_ok_and(f64::is_finite) =>
        {
            "".into()
        }
        "color"
            if raw.len() == 7
                && raw.starts_with('#')
                && raw.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit) =>
        {
            raw.to_ascii_lowercase().into()
        }
        "color" => "#000000".into(),
        "range" if raw.is_empty() => "50".into(),
        "text" | "tel" | "password" | "search" | "url" | "email" => {
            let value = if matches!(kind, "url" | "email") {
                raw.trim_ascii()
            } else {
                raw
            };
            if value.contains(['\r', '\n']) {
                value.replace(['\r', '\n'], "").into()
            } else {
                value.into()
            }
        }
        _ => raw.into(),
    }
}

impl Tree {
    pub(super) fn input_type(&self, id: NodeId) -> &'static str {
        let Some(raw) = self[id].attr("type") else {
            return "text";
        };
        [
            "text",
            "checkbox",
            "radio",
            "button",
            "color",
            "date",
            "datetime-local",
            "email",
            "file",
            "hidden",
            "image",
            "month",
            "number",
            "password",
            "range",
            "reset",
            "search",
            "submit",
            "tel",
            "time",
            "url",
            "week",
        ]
        .into_iter()
        .find(|s| raw.eq_ignore_ascii_case(s))
        .unwrap_or("text")
    }

    pub(super) fn checked(&self, id: NodeId) -> bool {
        self[id]
            .form
            .as_ref()
            .and_then(|f| f.checked)
            .unwrap_or_else(|| self[id].attr("checked").is_some())
    }

    pub(super) fn selected(&self, id: NodeId) -> bool {
        self[id]
            .form
            .as_ref()
            .and_then(|f| f.selected)
            .unwrap_or_else(|| self[id].attr("selected").is_some())
    }

    pub(super) fn indeterminate(&self, id: NodeId) -> bool {
        self[id].form.as_ref().is_some_and(|f| f.indeterminate)
    }

    pub(super) fn disabled(&self, id: NodeId) -> bool {
        let node = &self[id];
        if node.attr("disabled").is_some() {
            return true;
        }
        let option = matches!(node.name.as_str(), "option" | "optgroup");
        let mut child = id;
        while let Some(parent) = self[child].parent {
            let ancestor = &self[parent];
            if ancestor.namespace == HTML && ancestor.attr("disabled").is_some() {
                match ancestor.name.as_str() {
                    "optgroup" if option => return true,
                    "select" if option && !self.rules.independent_option_disabledness => {
                        return true;
                    }
                    // The first legend exempts only this fieldset, not an outer one.
                    "fieldset"
                        if (!option || !self.rules.independent_option_disabledness)
                            && (self[child].name != "legend"
                                || ancestor.children.iter().copied().find(|&n| {
                                    self[n].namespace == HTML && self[n].name == "legend"
                                }) != Some(child)) =>
                    {
                        return true;
                    }
                    _ => (),
                }
            }
            child = parent;
        }
        false
    }

    pub(super) fn form_owner(&self, id: NodeId) -> Option<NodeId> {
        if let Some(name) = self[id].attr("form") {
            let root = self.root(id);
            if self[root].kind != 9 || name.is_empty() {
                return None;
            }
            return self
                .subtree(root)
                .find(|&n| self[n].attr("id") == Some(name))
                .filter(|&n| self[n].namespace == HTML && self[n].name == "form");
        }
        std::iter::successors(self[id].parent, |&n| self[n].parent)
            .find(|&n| self[n].namespace == HTML && self[n].name == "form")
    }

    fn radio_key(&self, id: NodeId) -> Option<(Option<NodeId>, &str)> {
        let name = self[id].attr("name").filter(|n| !n.is_empty())?;
        (self[id].namespace == HTML && self[id].name == "input" && self.input_type(id) == "radio")
            .then(|| (self.form_owner(id), name))
    }

    pub(super) fn radio_group_checked(&self, id: NodeId) -> bool {
        self.checked(id)
            || self.radio_key(id).is_some_and(|key| {
                self.subtree(self.root(id))
                    .any(|n| self.checked(n) && self.radio_key(n) == Some(key))
            })
    }

    fn check_radios(&mut self, radios: &[NodeId], inserted: bool) {
        let Some(&first) = radios.first() else { return };
        let root = self.root(first);
        let mut winners = HashMap::new();
        for &radio in radios {
            if let Some(key) = self.radio_key(radio)
                && (!inserted || self[root].kind == 9 || key.0.is_some())
            {
                winners.insert(key, radio);
            }
        }
        if winners.is_empty() {
            return;
        }
        let others: Vec<_> = self
            .subtree(root)
            .filter(|&id| {
                self.checked(id)
                    && self
                        .radio_key(id)
                        .and_then(|key| winners.get(&key))
                        .is_some_and(|&winner| winner != id)
            })
            .collect();
        for other in others {
            let state = self[other].form.get_or_insert_default();
            state.checked = Some(false);
            state.checked_dirty = true;
        }
    }

    fn select_owner(&self, id: NodeId) -> Option<NodeId> {
        let mut parent = self[id].parent?;
        if self[parent].name == "optgroup" {
            parent = self[parent].parent?;
        }
        (self[parent].name == "select" && self[parent].namespace == HTML).then_some(parent)
    }

    fn options(&self, select: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.subtree(select).skip(1).filter(move |&n| {
            self[n].name == "option"
                && self[n].namespace == HTML
                && self.select_owner(n) == Some(select)
        })
    }

    // A single-select prefers a newly selected option, then the last selected
    // item, then its first available option unless rendered as a list box.
    fn normalize_select(&mut self, select: NodeId, preferred: Option<NodeId>) {
        let node = &self[select];
        if node.attr("multiple").is_some() {
            return;
        }
        let list = node
            .attr("size")
            .and_then(|s| s.parse::<u32>().ok())
            .unwrap_or(0)
            > 1;
        let chosen = preferred
            .or_else(|| self.options(select).filter(|&n| self.selected(n)).last())
            .or_else(|| {
                if list {
                    return None;
                }
                self.options(select).find(|&n| {
                    let option = &self[n];
                    option.attr("disabled").is_none()
                        && !option.parent.is_some_and(|p| {
                            self[p].name == "optgroup" && self[p].attr("disabled").is_some()
                        })
                })
            });
        let changed: Vec<_> = self
            .options(select)
            .filter(|&n| self.selected(n) != (Some(n) == chosen))
            .collect();
        for id in changed {
            self[id].form.get_or_insert_default().selected = Some(Some(id) == chosen);
        }
    }

    pub(super) fn form_inserted(&mut self, roots: &[NodeId]) {
        let mut selects = HashMap::new();
        let mut radios = Vec::new();
        // Most edits insert text or a leaf element. Avoid a traversal stack
        // for those, and normalize each affected group once per batch.
        for &root in roots {
            let node = &self[root];
            if node.children.is_empty() && !matches!(node.name.as_str(), "option" | "input") {
                continue;
            }
            for id in self.subtree(root) {
                if self[id].namespace != HTML {
                    continue;
                }
                match self[id].name.as_str() {
                    "option" => {
                        if let Some(select) = self.select_owner(id) {
                            let preferred = selects.entry(select).or_default();
                            if self.selected(id) {
                                *preferred = Some(id);
                            }
                        }
                    }
                    "input" if self.checked(id) && self.input_type(id) == "radio" => {
                        radios.push(id)
                    }
                    _ => (),
                }
            }
        }
        for (select, preferred) in selects {
            self.normalize_select(select, preferred);
        }
        self.check_radios(&radios, true);
    }

    pub(super) fn form_removed(&mut self, parent: NodeId) {
        match self[parent].name.as_str() {
            "select" => self.normalize_select(parent, None),
            "optgroup" => {
                if let Some(select) = self.select_owner(parent) {
                    self.normalize_select(select, None);
                }
            }
            _ => (),
        }
    }

    pub(super) fn form_attr_changed(&mut self, id: NodeId, name: &str) {
        let node = &self[id];
        if node.namespace != HTML {
            return;
        }
        match (node.name.as_str(), name) {
            ("input", "checked" | "type" | "name" | "form") => {
                if name == "checked" && !node.form.as_ref().is_some_and(|f| f.checked_dirty) {
                    self[id].form.get_or_insert_default().checked = None;
                }
                let kind = self.input_type(id);
                if name == "type"
                    && (reflects_value(kind) || kind == "file")
                    && let Some(value) = self[id].form.as_mut().and_then(|f| f.value.take())
                    && !value.is_empty()
                    && kind != "file"
                {
                    self.set_attr(id, "value", Some(&value));
                }
                if kind == "radio" && self.checked(id) {
                    self.check_radios(&[id], false);
                }
            }
            ("option", "selected") if !node.form.as_ref().is_some_and(|f| f.selected_dirty) => {
                self[id].form.get_or_insert_default().selected = None;
                if let Some(select) = self.select_owner(id) {
                    self.normalize_select(select, self.selected(id).then_some(id));
                }
            }
            ("select", "multiple" | "size") => self.normalize_select(id, None),
            _ => (),
        }
    }

    pub(super) fn value(&self, id: NodeId) -> Cow<'_, str> {
        let node = &self[id];
        let dirty = node.form.as_ref().and_then(|state| state.value.as_deref());
        match node.name.as_str() {
            "textarea" => {
                if let Some(text) = dirty {
                    text.into()
                } else {
                    let text: String = node
                        .children
                        .iter()
                        .copied()
                        .filter(|&n| self[n].kind == 3)
                        .map(|n| self[n].text.as_str())
                        .collect();
                    normalize_lines(&text).into_owned().into()
                }
            }
            "option" => {
                if let Some(value) = node.attr("value") {
                    value.into()
                } else {
                    let text: String = self
                        .subtree(id)
                        .filter(|&n| self[n].kind == 3)
                        .map(|n| self[n].text.as_str())
                        .collect();
                    text.split_ascii_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .into()
                }
            }
            "select" => self
                .options(id)
                .find(|&n| self.selected(n))
                .map_or_else(Cow::default, |n| self.value(n)),
            _ => {
                let kind = self.input_type(id);
                let fallback = if matches!(kind, "checkbox" | "radio") {
                    "on"
                } else {
                    ""
                };
                input_value(
                    kind,
                    dirty.or_else(|| node.attr("value")).unwrap_or(fallback),
                )
            }
        }
    }

    fn set_value(&mut self, id: NodeId, value: &str) -> ResultValue {
        match self[id].name.as_str() {
            "select" => {
                let options: Vec<_> = self.options(id).collect();
                let chosen = options.iter().copied().find(|&n| self.value(n) == value);
                for n in options {
                    let state = self[n].form.get_or_insert_default();
                    state.selected = Some(Some(n) == chosen);
                    state.selected_dirty |= Some(n) == chosen;
                }
            }
            "textarea" => {
                self[id].form.get_or_insert_default().value =
                    Some(normalize_lines(value).into_owned())
            }
            "input" => {
                let kind = self.input_type(id);
                if kind == "file" && !value.is_empty() {
                    return ResultValue::Throw(DomException::new(
                        "Failed to set the 'value' property on 'HTMLInputElement': This input element accepts a filename, which may only be programmatically set to the empty string.".into(),
                        "InvalidStateError".into()));
                }
                if reflects_value(kind) {
                    self.set_attr(id, "value", Some(value));
                } else {
                    self[id].form.get_or_insert_default().value =
                        Some(input_value(kind, value).into_owned());
                }
            }
            _ => self.set_attr(id, "value", Some(value)),
        }
        ResultValue::Undefined
    }

    pub(super) fn form(
        &mut self,
        id: NodeId,
        key: &str,
        write: bool,
        args: &[Argument],
    ) -> Option<ResultValue> {
        use ResultValue::{Bool, Text, Undefined};
        let attr = match key {
            "defaultChecked" => "checked",
            "defaultSelected" => "selected",
            "readOnly" => "readonly",
            _ => key,
        };
        if !write {
            return Some(match key {
                "checked" => Bool(self.checked(id)),
                "indeterminate" => Bool(self.indeterminate(id)),
                "selected" => Bool(self.selected(id)),
                "value" => Text(self.value(id).into_owned()),
                "type" => Text(self.input_type(id).into()),
                "name" | "placeholder" => Text(self[id].attr(attr).unwrap_or_default().into()),
                _ => Bool(self[id].attr(attr).is_some()),
            });
        }
        let arg = args.first()?;
        if key == "value" {
            return Some(self.set_value(id, arg.text().unwrap_or_default()));
        }
        match (key, arg) {
            ("checked", Argument::Bool(value)) => {
                let state = self[id].form.get_or_insert_default();
                state.checked = Some(*value);
                state.checked_dirty = true;
                if *value && self.input_type(id) == "radio" {
                    self.check_radios(&[id], false);
                }
            }
            ("selected", Argument::Bool(value)) => {
                let state = self[id].form.get_or_insert_default();
                state.selected = Some(*value);
                state.selected_dirty = true;
                if let Some(select) = self.select_owner(id) {
                    self.normalize_select(select, value.then_some(id));
                }
            }
            ("indeterminate", Argument::Bool(value)) => {
                self[id].form.get_or_insert_default().indeterminate = *value
            }
            (_, Argument::Bool(value)) => self.set_attr(id, attr, value.then_some("")),
            (_, Argument::Text(value)) => self.set_attr(id, attr, Some(value)),
            _ => return None,
        }
        Some(Undefined)
    }
}
