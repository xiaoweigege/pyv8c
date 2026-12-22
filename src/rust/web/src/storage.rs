//! A namespace lives as long as its Profile (local) or top-level page (session).
//! Retiring a document revokes its wrappers without clearing a shared area.
use crate::Object;
use indexmap::IndexMap;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

/// Chromium's nominal per-origin quota in UTF-16 bytes.
const QUOTA: usize = 10 * 1024 * 1024;

#[derive(Default)]
pub struct Namespace(Mutex<HashMap<String, Arc<Mutex<Area>>>>);

pub struct Storage(Option<Arc<Mutex<Area>>>);

#[derive(Default)]
pub struct Area {
    entries: IndexMap<Vec<u16>, Vec<u16>>,
    bytes: usize,
}

impl Namespace {
    pub fn open(&self, origin: &str) -> Object {
        let mut areas = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let storage = areas.entry(origin.to_owned()).or_default().clone();
        Object::new("Storage", None, Storage(Some(storage)))
    }
}

impl Storage {
    pub fn revoke(object: &mut Object) {
        if let Some(storage) = object.data.downcast_mut::<Self>() {
            storage.0 = None;
        }
    }
    pub fn revoked(object: &Object) -> bool {
        object
            .data
            .downcast_ref::<Self>()
            .is_some_and(|s| s.0.is_none())
    }
    pub fn area(object: &Object) -> Option<MutexGuard<'_, Area>> {
        let store = object.data.downcast_ref::<Self>()?;
        Some(store.0.as_ref()?.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Area {
    pub fn keys(&self) -> impl ExactSizeIterator<Item = &[u16]> {
        self.entries.keys().map(Vec::as_slice)
    }
    pub fn get(&self, key: &[u16]) -> Option<&[u16]> {
        self.entries.get(key).map(Vec::as_slice)
    }
    /// Quota check and commit are a single operation under the area's lock.
    pub fn set(&mut self, key: &[u16], value: &[u16]) -> bool {
        let before = self.get(key).map_or(0, |v| key.len() + v.len());
        let next = self.bytes - 2 * before + 2 * (key.len() + value.len());
        if next > QUOTA {
            return false;
        }
        self.bytes = next;
        self.entries.insert(key.to_vec(), value.to_vec());
        true
    }
    pub fn remove(&mut self, key: &[u16]) {
        if let Some(value) = self.entries.swap_remove(key) {
            self.bytes -= 2 * (key.len() + value.len());
        }
    }
    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}
