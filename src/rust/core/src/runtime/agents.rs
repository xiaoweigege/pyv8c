//! Effective origin identities, independent of URL spelling and V8 handles.
use super::lifecycle::{DocumentToken, ObjectGraph};
use crate::error::ErrorCode;
use std::collections::HashMap;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Origin {
    Opaque(u64),
    Tuple {
        scheme: String,
        host: String,
        port: u16,
    },
}

#[derive(Default)]
pub(crate) struct Agents {
    next: u64,
    identities: HashMap<(u64, Origin), (u64, usize)>,
    realms: HashMap<u64, (u64, Origin, u64)>,
}
#[repr(u32)]
#[derive(Debug, PartialEq)]
pub(crate) enum Access {
    Deny,
    SameOrigin,
    Window,
    Parent,
    Top,
    Length,
    Closed,
    Null,
    Undefined,
    Child,
}
pub(crate) enum WindowKey<'a> {
    Check,
    Name(&'a str),
    ToStringTag,
    HasInstance,
    IsConcatSpreadable,
    OtherSymbol,
    Index,
}
impl Agents {
    pub(crate) fn agent_for(&self, realm: u64) -> Option<u64> {
        self.realms.get(&realm).map(|entry| entry.2)
    }
    pub fn access(&self, caller: u64, target: u64, key: WindowKey<'_>) -> Access {
        use WindowKey::*;
        let (Some(a), Some(b)) = (self.realms.get(&caller), self.realms.get(&target)) else {
            return Access::Deny;
        };
        if a.2 == b.2 {
            return Access::SameOrigin;
        }
        match key {
            Name("window" | "self" | "frames") => Access::Window,
            Name("parent") => Access::Parent,
            Name("top") => Access::Top,
            Name("length") => Access::Length,
            Name("closed") => Access::Closed,
            Name("opener") => Access::Null,
            Name("then") | ToStringTag | HasInstance | IsConcatSpreadable => Access::Undefined,
            Index => Access::Child,
            _ => Access::Deny,
        }
    }
    pub fn same_origin(&self, a: u64, b: u64) -> bool {
        self.access(a, b, WindowKey::Check) == Access::SameOrigin
    }
    // A retired Context still owns its queue until V8 clears the weak handle.
    pub fn release(&mut self, realm: u64) -> Result<u64, ErrorCode> {
        let (profile, origin, agent) =
            self.realms.remove(&realm).ok_or(ErrorCode::UnknownObject)?;
        let key = (profile, origin);
        let (_, count) = self.identities.get_mut(&key).expect("bound origin");
        *count -= 1;
        if *count != 0 {
            return Ok(0);
        }
        self.identities.remove(&key);
        Ok(agent)
    }
    pub fn bind(
        &mut self,
        graph: &ObjectGraph,
        document: DocumentToken,
        realm: u64,
        tuple: Option<(String, String, u16)>,
        inherit: u64,
    ) -> Result<u64, ErrorCode> {
        graph.validate(document)?;
        if realm == 0 || self.realms.contains_key(&realm) || (tuple.is_some() && inherit != 0) {
            return Err(ErrorCode::InvalidArgument);
        }
        let profile = graph.info(document.page)?.parent.id;
        let origin = if inherit != 0 {
            let (parent, origin, _) = self.realms.get(&inherit).ok_or(ErrorCode::UnknownObject)?;
            if *parent != profile {
                return Err(ErrorCode::InvalidArgument);
            }
            origin.clone()
        } else if let Some((scheme, host, port)) = tuple {
            // This boundary consumes an effective origin, not a URL. Creation
            // relationships supply inherited origins explicitly, including blob.
            if scheme.is_empty()
                || host.is_empty()
                || !scheme.bytes().enumerate().all(|(i, b)| {
                    b.is_ascii_lowercase() || (i > 0 && (b.is_ascii_digit() || b"+-.".contains(&b)))
                })
                || !host
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".:-[]".contains(&b))
            {
                return Err(ErrorCode::InvalidArgument);
            }
            Origin::Tuple { scheme, host, port }
        } else {
            Origin::Opaque(realm)
        };
        let key = (profile, origin.clone());
        let agent = if let Some((id, count)) = self.identities.get_mut(&key) {
            *count += 1;
            *id
        } else {
            self.next = self.next.checked_add(1).ok_or(ErrorCode::Overflow)?;
            self.identities.insert(key, (self.next, 1));
            self.next
        };
        self.realms.insert(realm, (profile, origin, agent));
        Ok(agent)
    }
}

#[cfg(test)]
mod access_tests {
    use super::*;

    #[test]
    fn cross_origin_window_surface_is_explicit() {
        let mut agents = Agents::default();
        let origin = Origin::Tuple {
            scheme: "https".into(),
            host: "a.test".into(),
            port: 443,
        };
        agents.realms.insert(1, (7, origin.clone(), 1));
        agents.realms.insert(2, (7, origin, 1));
        agents.realms.insert(
            3,
            (
                7,
                Origin::Tuple {
                    scheme: "https".into(),
                    host: "b.test".into(),
                    port: 443,
                },
                2,
            ),
        );
        use WindowKey::*;
        assert_eq!(agents.access(1, 2, Name("document")), Access::SameOrigin);
        assert_eq!(agents.access(1, 3, Name("parent")), Access::Parent);
        assert_eq!(agents.access(1, 3, Name("document")), Access::Deny);
        assert_eq!(agents.access(1, 3, ToStringTag), Access::Undefined);
        assert_eq!(agents.access(1, 3, OtherSymbol), Access::Deny);
        assert_eq!(agents.access(1, 3, Index), Access::Child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn origin_identity_is_profile_scoped_and_inheritance_preserves_opaque_identity() {
        let mut graph = ObjectGraph::default();
        let browser = graph.create_browser().unwrap();
        let profile = graph.create_profile(browser).unwrap();
        let page = graph.create_page(profile).unwrap();
        let token = graph.current_document(page).unwrap();
        let mut agents = Agents::default();
        let a = agents.bind(&graph, token, 1, None, 0).unwrap();
        assert_eq!(agents.bind(&graph, token, 2, None, 1), Ok(a));
        assert_eq!(agents.release(1), Ok(0));
        assert_eq!(agents.access(1, 2, WindowKey::Index), Access::Deny);
        assert_eq!(agents.release(2), Ok(a));
        assert_eq!(agents.release(2), Err(ErrorCode::UnknownObject));
        assert!(agents.identities.is_empty());
        assert_ne!(agents.bind(&graph, token, 3, None, 0), Ok(a));
        let tuple = || Some(("https".into(), "example.test".into(), 443));
        let b = agents.bind(&graph, token, 4, tuple(), 0).unwrap();
        assert_eq!(agents.bind(&graph, token, 5, tuple(), 0), Ok(b));
        let profile2 = graph.create_profile(browser).unwrap();
        let page2 = graph.create_page(profile2).unwrap();
        let token2 = graph.current_document(page2).unwrap();
        assert_ne!(agents.bind(&graph, token2, 6, tuple(), 0), Ok(b));
        assert_eq!(
            agents.bind(&graph, token2, 7, None, 4),
            Err(ErrorCode::InvalidArgument)
        );
        assert_eq!(
            agents.bind(&graph, token, 8, Some(("HTTPS".into(), "x".into(), 443)), 0),
            Err(ErrorCode::InvalidArgument)
        );
    }
}
