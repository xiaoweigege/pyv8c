//! Native Web API capabilities. No engine handles, IDL archives or page state.
use std::{any::Any, borrow::Cow};

pub mod document;
pub mod environment;
pub mod events;
pub mod exception;
mod point;
mod rect;
pub mod service;
#[cfg(test)]
mod tests;
pub mod timers;
pub mod timing;
pub mod tree;
pub mod values;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Construct,
    Static,
    Get,
    Set,
    Method,
}

#[derive(Debug, Clone, Copy)]
pub struct Capability {
    pub interface: &'static str,
    pub member: &'static str,
    pub action: Action,
    /// Names in native argument order. Dictionary conversion reads the fields
    /// in Web IDL order first, then supplies numbers in this order.
    pub fields: &'static [&'static str],
    pub invoke: fn(Option<&mut Object>, &[f64]) -> Value,
}

/// The native type and its permitted base view are independent of JS prototypes.
#[derive(Debug)]
pub struct Object {
    interface: Cow<'static, str>,
    base: Option<&'static str>,
    data: Box<dyn Any + Send>,
}

impl Object {
    fn new<T: Any + Send>(
        interface: impl Into<Cow<'static, str>>,
        base: Option<&'static str>,
        data: T,
    ) -> Self {
        Self {
            interface: interface.into(),
            base,
            data: Box::new(data),
        }
    }

    pub fn dom_implementation() -> Self {
        Self::new("DOMImplementation", None, ())
    }

    /// A legal IDL constructor without a domain implementation. Its brand
    /// comes from the loaded archive, not a second static capability list.
    pub fn placeholder(interface: &str, event_target: bool) -> Self {
        if event_target {
            events::target_for(interface.to_owned())
        } else {
            Self::new(interface.to_owned(), None, ())
        }
    }

    pub fn interface(&self) -> &str {
        &self.interface
    }

    pub fn supports(&self, interface: &str) -> bool {
        self.interface == interface || self.base == Some(interface)
    }

    fn borrow<T: Any>(&mut self, interface: &str) -> Option<&mut T> {
        if !self.supports(interface) {
            return None;
        }
        self.data.downcast_mut()
    }
}

#[derive(Debug)]
pub enum Value {
    Undefined,
    Number(f64),
    Record(Vec<(&'static str, f64)>),
    Object(Object),
}

impl From<f64> for Value {
    fn from(value: f64) -> Self {
        Self::Number(value)
    }
}

impl From<Vec<(&'static str, f64)>> for Value {
    fn from(value: Vec<(&'static str, f64)>) -> Self {
        Self::Record(value)
    }
}

pub fn capabilities() -> Vec<Capability> {
    let mut entries = Vec::new();
    rect::register(&mut entries);
    point::register(&mut entries);
    entries
}
