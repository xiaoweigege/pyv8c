//! Read non-structural selectors from the same nodes used by IDL accessors.
use super::{Element, ElementRef, HTML, State};

impl ElementRef<'_> {
    fn ancestors(self) -> impl Iterator<Item = Self> {
        std::iter::successors(Some(self), Element::parent_element)
    }

    pub(super) fn matches_state(&self, state: &State) -> bool {
        let node = &self.tree[self.id];
        let name = node.name.as_str();
        let html = node.namespace == HTML;
        let pc = &*state.name;
        let control = html && matches!(name, "input" | "textarea" | "button" | "select");
        match pc {
            "any-link" | "-webkit-any-link" | "link" => self.is_link(),
            "defined" => !html || !name.contains('-'),
            "dir" | "lang" => {
                self.matches_language(pc, state.argument.as_deref().unwrap_or_default())
            }
            "open" => html && matches!(name, "details" | "dialog") && node.attr("open").is_some(),
            "enabled" | "disabled" => {
                (control || html && matches!(name, "option" | "optgroup" | "fieldset"))
                    && self.tree.disabled(self.id) == (pc == "disabled")
            }
            "required" | "optional" => control && self.required() == (pc == "required"),
            "read-only" | "read-write" => self.editable() == (pc == "read-write"),
            "checked" if html && name == "input" => {
                self.tree.checked(self.id)
                    && match self.tree.input_type(self.id) {
                        "checkbox" => !self.tree.indeterminate(self.id),
                        "radio" => true,
                        _ => false,
                    }
            }
            "checked" => html && name == "option" && self.tree.selected(self.id),
            "indeterminate" => html && self.indeterminate(),
            "placeholder-shown" => {
                html && node.attr("placeholder").is_some()
                    && (name == "textarea" || name == "input" && self.placeholder_input())
                    && self.tree.value(self.id).is_empty()
            }
            "default" => html && self.default_control(),
            "valid" | "invalid" => html && self.validity() == Some(pc == "valid"),
            // No browsing history, user actions or custom element states on this tree.
            _ => false,
        }
    }

    fn matches_language(&self, key: &str, value: &str) -> bool {
        if key == "dir" {
            let direction = self.ancestors().find_map(|a| {
                a.tree[a.id].attr("dir").filter(|dir| {
                    dir.eq_ignore_ascii_case("ltr") || dir.eq_ignore_ascii_case("rtl")
                })
            });
            return direction.unwrap_or("ltr").eq_ignore_ascii_case(value);
        }
        let attr = self.ancestors().find_map(|a| a.tree[a.id].attr("lang"));
        attr.is_some_and(|language| {
            language.eq_ignore_ascii_case(value)
                || language.as_bytes().get(value.len()) == Some(&b'-')
                    && language[..value.len()].eq_ignore_ascii_case(value)
        })
    }

    fn placeholder_input(&self) -> bool {
        matches!(
            self.tree.input_type(self.id),
            "text" | "number" | "search" | "url" | "tel" | "email" | "password"
        )
    }

    fn editable(&self) -> bool {
        let node = &self.tree[self.id];
        if node.namespace == HTML && matches!(node.name.as_str(), "input" | "textarea") {
            return !self.tree.disabled(self.id)
                && node.attr("readonly").is_none()
                && (node.name == "textarea"
                    || self.placeholder_input()
                    || matches!(
                        self.tree.input_type(self.id),
                        "date" | "time" | "datetime-local" | "month" | "week"
                    ));
        }
        self.ancestors()
            .find_map(|a| {
                let attr = a.tree[a.id].attr("contenteditable")?;
                match attr.to_ascii_lowercase().as_str() {
                    "true" | "" | "plaintext-only" => Some(true),
                    "false" => Some(false),
                    _ => None,
                }
            })
            .unwrap_or(false)
    }

    fn required(&self) -> bool {
        let node = &self.tree[self.id];
        node.attr("required").is_some()
            && match node.name.as_str() {
                "textarea" | "select" => true,
                "input" => !matches!(
                    self.tree.input_type(self.id),
                    "range" | "color" | "hidden" | "button" | "submit" | "reset" | "image"
                ),
                _ => false,
            }
    }

    fn indeterminate(&self) -> bool {
        let node = &self.tree[self.id];
        match node.name.as_str() {
            "progress" => node.attr("value").is_none(),
            "input" => match self.tree.input_type(self.id) {
                "checkbox" => self.tree.indeterminate(self.id),
                "radio" => !self.tree.radio_group_checked(self.id),
                _ => false,
            },
            _ => false,
        }
    }

    fn submit_button(&self) -> bool {
        let node = &self.tree[self.id];
        match node.name.as_str() {
            "input" => matches!(self.tree.input_type(self.id), "submit" | "image"),
            "button" => node.attr("type").is_none_or(|ty| {
                !ty.eq_ignore_ascii_case("button") && !ty.eq_ignore_ascii_case("reset")
            }),
            _ => false,
        }
    }

    fn default_control(&self) -> bool {
        let node = &self.tree[self.id];
        if self.submit_button() {
            return self.tree.form_owner(self.id).is_some_and(|form| {
                self.tree
                    .subtree(form)
                    .find(|&id| self.element(id).is_some_and(|e| e.submit_button()))
                    == Some(self.id)
            });
        }
        match node.name.as_str() {
            "input" => {
                matches!(self.tree.input_type(self.id), "checkbox" | "radio")
                    && node.attr("checked").is_some()
            }
            "option" => node.attr("selected").is_some(),
            _ => false,
        }
    }

    // Only constraints represented by the current form state are evaluated.
    fn validity(&self) -> Option<bool> {
        let node = &self.tree[self.id];
        if matches!(node.name.as_str(), "fieldset" | "form") {
            return Some(!self.tree.subtree(self.id).skip(1).any(|id| {
                matches!(
                    self.tree[id].name.as_str(),
                    "input" | "textarea" | "select" | "button"
                ) && self.element(id).and_then(|e| e.validity()) == Some(false)
            }));
        }
        if !matches!(
            node.name.as_str(),
            "input" | "textarea" | "select" | "button"
        ) || self.tree.disabled(self.id)
            || node.attr("readonly").is_some()
        {
            return None;
        }
        if node.name == "input"
            && matches!(
                self.tree.input_type(self.id),
                "hidden" | "button" | "image" | "reset"
            )
            || node.name == "button" && !self.submit_button()
        {
            return None;
        }
        if !self.required() {
            return Some(true);
        }
        Some(match node.name.as_str() {
            "input" if self.tree.input_type(self.id) == "checkbox" => self.tree.checked(self.id),
            "input" if self.tree.input_type(self.id) == "radio" => {
                node.attr("name").is_none_or(str::is_empty)
                    || self.tree.radio_group_checked(self.id)
            }
            _ => !self.tree.value(self.id).is_empty(),
        })
    }
}
