//! Live views are invalidated by structure and (for class/name queries) attribute
//! changes. A static result owns only stable IDs, never copies of the nodes.
use super::{HTML, NodeId, Tree};
use crate::{
    Object,
    service::{Argument, ResultValue},
};
use std::collections::HashSet;

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub enum Filter {
    ChildNodes,
    Children,
    Tag(String),
    Name(String),
    Namespace(String, String),
    Classes(Vec<String>),
    Static,
}

pub struct Collection {
    pub root: NodeId,
    pub filter: Filter,
    members: Vec<NodeId>,
    version: Option<(u64, u64)>,
}
impl Collection {
    pub(super) fn new(root: NodeId, filter: Filter) -> Self {
        Self {
            root,
            filter,
            members: vec![],
            version: None,
        }
    }
    pub(super) fn snapshot(root: NodeId, ids: Vec<NodeId>) -> Self {
        Self {
            members: ids,
            ..Self::new(root, Filter::Static)
        }
    }
    pub fn brand(&self) -> &'static str {
        match self.filter {
            Filter::ChildNodes | Filter::Name(_) | Filter::Static => "NodeList",
            _ => "HTMLCollection",
        }
    }
    pub fn object(&self) -> Object {
        Object::new(self.brand(), None, ())
    }
    pub fn static_members(&self) -> Option<&[NodeId]> {
        (self.filter == Filter::Static).then_some(&self.members)
    }
    pub fn members<'a>(&'a mut self, tree: &'a Tree) -> &'a [NodeId] {
        if self.filter == Filter::Static {
            return &self.members;
        }
        if self.filter == Filter::ChildNodes {
            return &tree[self.root].children;
        }
        let version = (
            tree.structure,
            if matches!(self.filter, Filter::Classes(_) | Filter::Name(_)) {
                tree.attributes
            } else {
                0
            },
        );
        if self.version != Some(version) {
            self.members.clear();
            match &self.filter {
                Filter::Children => self.members.extend(
                    tree[self.root]
                        .children
                        .iter()
                        .copied()
                        .filter(|&id| tree[id].kind == 1),
                ),
                filter => self
                    .members
                    .extend(tree.subtree(self.root).skip(1).filter(|&id| {
                        let node = &tree[id];
                        if node.kind != 1 {
                            return false;
                        }
                        match filter {
                            Filter::Name(name) => {
                                node.namespace == HTML && node.attr("name") == Some(name.as_str())
                            }
                            Filter::Tag(tag) => {
                                tag == "*"
                                    || if node.namespace == HTML {
                                        node.name.eq_ignore_ascii_case(tag)
                                    } else {
                                        node.qualified() == *tag
                                    }
                            }
                            Filter::Namespace(ns, name) => {
                                (ns == "*" || *ns == node.namespace)
                                    && (name == "*" || *name == node.name)
                            }
                            Filter::Classes(wanted) => {
                                !wanted.is_empty()
                                    && node.attr("class").is_some_and(|s| {
                                        wanted.iter().all(|c| {
                                            s.split_ascii_whitespace().any(|token| token == c)
                                        })
                                    })
                            }
                            _ => false,
                        }
                    })),
            }
            self.version = Some(version);
        }
        &self.members
    }
    pub fn item(&mut self, tree: &Tree, index: u32) -> Option<NodeId> {
        self.members(tree).get(index as usize).copied()
    }
    pub fn named(&mut self, tree: &Tree, name: &str) -> Option<NodeId> {
        if name.is_empty() || self.brand() != "HTMLCollection" {
            return None;
        }
        let members = self.members(tree);
        let mut by_name = None;
        for &id in members {
            let n = &tree[id];
            if n.attr("id") == Some(name) {
                return Some(id);
            }
            if by_name.is_none() && n.namespace == HTML && n.attr("name") == Some(name) {
                by_name = Some(id);
            }
        }
        by_name
    }
    pub fn names(&mut self, tree: &Tree) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut names = vec![];
        for &id in self.members(tree) {
            let node = &tree[id];
            for value in [
                node.attr("id"),
                node.attr("name").filter(|_| node.namespace == HTML),
            ]
            .into_iter()
            .flatten()
            {
                if !value.is_empty() && seen.insert(value) {
                    names.push(value.to_owned());
                }
            }
        }
        names
    }
    pub fn invoke(&mut self, tree: &Tree, key: &str, args: &[Argument]) -> Option<ResultValue> {
        let id = match (key, args) {
            ("length", []) => return Some(ResultValue::Number(self.members(tree).len() as f64)),
            ("item", [Argument::Index(i)]) => self.item(tree, *i),
            ("namedItem", [Argument::Text(s)]) => self.named(tree, s),
            _ => return None,
        };
        Some(id.map_or(ResultValue::Null, ResultValue::Node))
    }
}
