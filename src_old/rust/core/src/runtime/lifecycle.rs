//! Browser ownership and document generations. No V8, Python or DOM nodes.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::ErrorCode;
type Result<T> = std::result::Result<T, ErrorCode>;
static NEXT_RUNTIME: AtomicU64 = AtomicU64::new(1);

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Handle {
    pub runtime: u64,
    pub id: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct DocumentToken {
    pub page: Handle,
    pub document: Handle,
    pub generation: u64,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObjectKind {
    Browser = 1,
    Profile = 2,
    Page = 3,
    Document = 4,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct ObjectInfo {
    pub object: Handle,
    pub parent: Handle,
    pub generation: u64,
    pub realm: u64,
    pub kind: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Default, Debug)]
pub struct GraphStats {
    pub created: u64,
    pub closed: u64,
    pub live: u64,
    pub browsers: u64,
    pub profiles: u64,
    pub pages: u64,
    pub documents: u64,
    pub realms: u64,
}

const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<Handle>() == 16 && align_of::<Handle>() == 8);
    assert!(offset_of!(Handle, runtime) == 0 && offset_of!(Handle, id) == 8);
    assert!(size_of::<DocumentToken>() == 40 && align_of::<DocumentToken>() == 8);
    assert!(offset_of!(DocumentToken, page) == 0);
    assert!(
        offset_of!(DocumentToken, document) == 16 && offset_of!(DocumentToken, generation) == 32
    );
    assert!(size_of::<ObjectInfo>() == 56 && align_of::<ObjectInfo>() == 8);
    assert!(offset_of!(ObjectInfo, object) == 0 && offset_of!(ObjectInfo, parent) == 16);
    assert!(offset_of!(ObjectInfo, generation) == 32 && offset_of!(ObjectInfo, realm) == 40);
    assert!(offset_of!(ObjectInfo, kind) == 48 && offset_of!(ObjectInfo, reserved) == 52);
    assert!(size_of::<GraphStats>() == 64 && align_of::<GraphStats>() == 8);
    assert!(offset_of!(GraphStats, realms) == 56);
    assert!(size_of::<ObjectKind>() == 4);
};

enum Object {
    Browser,
    Profile,
    Page { document: u64, generation: u64 },
    Document { generation: u64, realm: u64 },
}
impl Object {
    fn kind(&self) -> ObjectKind {
        match self {
            Self::Browser => ObjectKind::Browser,
            Self::Profile => ObjectKind::Profile,
            Self::Page { .. } => ObjectKind::Page,
            Self::Document { .. } => ObjectKind::Document,
        }
    }
}
struct Record {
    parent: u64,
    children: Vec<u64>,
    object: Object,
}

pub struct ObjectGraph {
    identity: u64,
    next_id: u64,
    records: HashMap<u64, Record>,
}
impl Default for ObjectGraph {
    fn default() -> Self {
        Self {
            identity: NEXT_RUNTIME
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
                .expect("Runtime identity exhausted"),
            next_id: 0,
            records: HashMap::new(),
        }
    }
}
impl ObjectGraph {
    pub fn identity(&self) -> u64 {
        self.identity
    }
    fn handle(&self, id: u64) -> Handle {
        if id == 0 {
            Handle::default()
        } else {
            Handle {
                runtime: self.identity,
                id,
            }
        }
    }
    fn record(&self, handle: Handle) -> Result<&Record> {
        if handle.runtime != self.identity || handle.id == 0 || handle.id > self.next_id {
            return Err(ErrorCode::UnknownObject);
        }
        self.records.get(&handle.id).ok_or(ErrorCode::Closed)
    }
    fn require(&self, handle: Handle, kind: ObjectKind) -> Result<&Record> {
        let record = self.record(handle)?;
        if record.object.kind() != kind {
            return Err(ErrorCode::InvalidArgument);
        }
        Ok(record)
    }
    fn reserve(&mut self, count: u64) -> Result<u64> {
        let first = self.next_id.checked_add(1).ok_or(ErrorCode::Overflow)?;
        self.next_id = self.next_id.checked_add(count).ok_or(ErrorCode::Overflow)?;
        Ok(first)
    }
    fn insert(&mut self, id: u64, parent: u64, object: Object) {
        self.records.insert(
            id,
            Record {
                parent,
                children: vec![],
                object,
            },
        );
        if parent != 0 {
            self.records.get_mut(&parent).unwrap().children.push(id);
        }
    }
    pub fn create_browser(&mut self) -> Result<Handle> {
        let id = self.reserve(1)?;
        self.insert(id, 0, Object::Browser);
        Ok(self.handle(id))
    }
    pub fn create_profile(&mut self, browser: Handle) -> Result<Handle> {
        self.require(browser, ObjectKind::Browser)?;
        let id = self.reserve(1)?;
        self.insert(id, browser.id, Object::Profile);
        Ok(self.handle(id))
    }
    pub fn create_page(&mut self, profile: Handle) -> Result<Handle> {
        self.require(profile, ObjectKind::Profile)?;
        // Reserve both IDs before modifying the graph: overflow must not leave
        // a Page without its initial Document.
        let page = self.reserve(2)?;
        let document = page + 1;
        self.insert(
            page,
            profile.id,
            Object::Page {
                document,
                generation: 1,
            },
        );
        self.insert(
            document,
            page,
            Object::Document {
                generation: 1,
                realm: 0,
            },
        );
        Ok(self.handle(page))
    }
    pub fn current_document(&self, page: Handle) -> Result<DocumentToken> {
        let record = self.require(page, ObjectKind::Page)?;
        let Object::Page {
            document,
            generation,
        } = record.object
        else {
            unreachable!()
        };
        Ok(DocumentToken {
            page,
            document: self.handle(document),
            generation,
        })
    }
    pub fn validate(&self, token: DocumentToken) -> Result<()> {
        let current = self.current_document(token.page)?;
        if token.document.runtime != self.identity {
            return Err(ErrorCode::UnknownObject);
        }
        if current != token {
            return Err(ErrorCode::StaleDocument);
        }
        self.require(token.document, ObjectKind::Document)?;
        Ok(())
    }
    pub fn replace_document(&mut self, expected: DocumentToken) -> Result<DocumentToken> {
        self.validate(expected)?;
        let generation = expected
            .generation
            .checked_add(1)
            .ok_or(ErrorCode::Overflow)?;
        let document = self.reserve(1)?;
        let page = self.records.get_mut(&expected.page.id).unwrap();
        page.children.clear();
        page.object = Object::Page {
            document,
            generation,
        };
        self.records.remove(&expected.document.id);
        self.insert(
            document,
            expected.page.id,
            Object::Document {
                generation,
                realm: 0,
            },
        );
        self.current_document(expected.page)
    }
    pub fn bind_realm(&mut self, token: DocumentToken, realm: u64) -> Result<()> {
        self.validate(token)?;
        if realm == 0 || self.records.values().any(|record| {
            matches!(record.object, Object::Document { realm: existing, .. } if existing == realm)
        }) { return Err(ErrorCode::InvalidArgument); }
        let record = self.records.get_mut(&token.document.id).unwrap();
        let Object::Document { realm: bound, .. } = &mut record.object else {
            unreachable!()
        };
        if *bound != 0 {
            return Err(ErrorCode::InvalidArgument);
        }
        *bound = realm;
        Ok(())
    }
    pub fn unbind_realm(&mut self, token: DocumentToken, realm: u64) -> Result<()> {
        self.validate(token)?;
        let record = self.records.get_mut(&token.document.id).unwrap();
        let Object::Document { realm: bound, .. } = &mut record.object else {
            unreachable!()
        };
        if realm == 0 || *bound != realm {
            return Err(ErrorCode::InvalidArgument);
        }
        *bound = 0;
        Ok(())
    }
    pub fn close(&mut self, handle: Handle) -> Result<()> {
        let record = match self.record(handle) {
            Err(ErrorCode::Closed) => return Ok(()),
            other => other?,
        };
        if record.object.kind() == ObjectKind::Document {
            return Err(ErrorCode::InvalidArgument);
        }
        let parent = record.parent;
        if parent != 0 {
            self.records
                .get_mut(&parent)
                .unwrap()
                .children
                .retain(|id| *id != handle.id);
        }
        let mut pending = vec![handle.id];
        while let Some(id) = pending.pop() {
            let record = self.records.remove(&id).unwrap();
            pending.extend(record.children);
        }
        Ok(())
    }
    pub fn info(&self, handle: Handle) -> Result<ObjectInfo> {
        let record = self.record(handle)?;
        let (generation, realm) = match record.object {
            Object::Page { generation, .. } => (generation, 0),
            Object::Document { generation, realm } => (generation, realm),
            _ => (0, 0),
        };
        Ok(ObjectInfo {
            object: handle,
            parent: self.handle(record.parent),
            generation,
            realm,
            kind: record.object.kind() as u32,
            reserved: 0,
        })
    }
    pub fn stats(&self) -> GraphStats {
        let mut stats = GraphStats {
            created: self.next_id,
            closed: self.next_id - self.records.len() as u64,
            live: self.records.len() as u64,
            ..GraphStats::default()
        };
        for record in self.records.values() {
            match record.object {
                Object::Browser => stats.browsers += 1,
                Object::Profile => stats.profiles += 1,
                Object::Page { .. } => stats.pages += 1,
                Object::Document { realm, .. } => {
                    stats.documents += 1;
                    stats.realms += u64::from(realm != 0);
                }
            }
        }
        stats
    }
    pub fn clear(&mut self) {
        self.records.clear();
    }
}

#[cfg(test)]
mod tests;
