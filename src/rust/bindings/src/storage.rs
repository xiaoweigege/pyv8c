//! Storage wrappers are Realm-local. Only an origin's UTF-16 map is shared.
use crate::{
    call::Session,
    data::{Arg, Input, Inputs, Return},
};
use pyv8c_web::{
    Action,
    storage::{Namespace, Storage},
};
use std::{collections::HashMap, sync::Arc};

pub(crate) type Profile = Arc<Namespace>;

#[derive(Default)]
pub(crate) struct State {
    pub profile: Profile,
    page: Namespace,
    wrappers: HashMap<(u32, bool), u64>,
}

impl State {
    pub fn retire(&mut self, realm: u32, objects: &mut HashMap<u64, pyv8c_web::Object>) {
        for local in [true, false] {
            if let Some(id) = self.wrappers.remove(&(realm, local))
                && let Some(object) = objects.get_mut(&id)
            {
                Storage::revoke(object);
            }
        }
    }
}

// Both ends of the lease are inside the engine DLL. The SDK and PyO3 only
// pass the opaque pointer to a new page while holding their own Arc.
#[unsafe(no_mangle)]
extern "C" fn nr_engine_profile_create() -> *mut Profile {
    Box::into_raw(Box::<Profile>::default())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn nr_engine_profile_destroy(profile: *mut Profile) {
    if !profile.is_null() {
        drop(unsafe { Box::from_raw(profile) });
    }
}

pub(crate) fn signature(owner: &str, key: &str, action: Action) -> Option<Inputs> {
    use Action::*;
    use Input::*;
    Some(match (owner, key, action) {
        ("Window", "localStorage" | "sessionStorage", Get)
        | ("Storage", "length", Get)
        | ("Storage", "clear", Method) => &[],
        ("Storage", "key", Method) => &[Unsigned],
        ("Storage", "getItem" | "removeItem", Method) => &[Text],
        ("Storage", "setItem", Method) => &[Text, Text],
        _ => return None,
    })
}

pub(crate) const UNAVAILABLE: &str = "Storage is unavailable for this origin.";
pub(crate) const QUOTA_ERROR: &str = "The storage quota has been exceeded.";

pub(crate) fn execute(
    s: &mut Session,
    owner: &str,
    key: &str,
    realm: u32,
    receiver: u64,
    args: &[Arg<'_>],
) -> Option<Return> {
    if owner == "Window" {
        let local = key == "localStorage";
        let pair = (realm, local);
        if let Some(&id) = s.storage.wrappers.get(&pair)
            && s.objects.contains_key(&id)
        {
            return Some(Return::SameObject(id));
        }
        let Some(origin) = s.services.loading.serialized_origin(realm) else {
            return Some(Return::Null);
        };
        if origin == "null" {
            return Some(Return::Exception("SecurityError", UNAVAILABLE));
        };
        let namespace = if local {
            &*s.storage.profile
        } else {
            &s.storage.page
        };
        let id = s.insert(namespace.open(origin));
        s.storage.wrappers.insert(pair, id);
        return Some(Return::SameObject(id));
    }
    let Some(mut area) = Storage::area(s.objects.get(&receiver)?) else {
        return Some(Return::Exception("SecurityError", UNAVAILABLE));
    };
    let item = |v: Option<&[u16]>| v.map_or(Return::Null, |s| Return::Text(s.to_vec()));
    Some(match (key, args) {
        ("length", []) => Return::Number(area.keys().len() as f64),
        ("key", [Arg::Number(n)]) => {
            let index = n.trunc().rem_euclid(4294967296.) as u32;
            item(area.keys().nth(index as usize))
        }
        ("getItem", [Arg::Text(name)]) => item(area.get(name)),
        ("setItem", [Arg::Text(name), Arg::Text(value)]) => {
            if !area.set(name, value) {
                return Some(Return::Exception("QuotaExceededError", QUOTA_ERROR));
            }
            Return::Undefined
        }
        ("removeItem", [Arg::Text(name)]) => {
            area.remove(name);
            Return::Undefined
        }
        ("clear", []) => {
            area.clear();
            Return::Undefined
        }
        _ => return None,
    })
}
