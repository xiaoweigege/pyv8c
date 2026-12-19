//! Resolve a validated definition package and exposure to a shared Window plan.
mod capability;
mod installation;
mod interface;
pub(crate) type Anchors = [u16; capability::ANCHORS.len()];
mod member;

use crate::{Exposure, Global, IdlPackage, Member, ResolvedPlan};
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;

#[derive(Default)]
struct Builder {
    names: HashMap<String, u32>,
    strings: Vec<u8>,
    members: Vec<Member>,
    setting_ids: Vec<(usize, u32)>,
    globals: Vec<Global>,
    objects: Vec<u16>,
}
impl Builder {
    fn offset(&mut self, name: &str) -> Result<u32> {
        if let Some(offset) = self.names.get(name) {
            return Ok(*offset);
        }
        ensure!(
            name.len() <= 4096
                && name
                    .bytes()
                    .next()
                    .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
            "invalid identifier {name}"
        );
        let offset = self.strings.len().try_into()?;
        self.strings.extend(name.as_bytes());
        self.strings.push(0);
        self.names.insert(name.to_owned(), offset);
        Ok(offset)
    }
}

pub(crate) fn build(package: &IdlPackage, env: &Exposure) -> Result<ResolvedPlan> {
    let definitions = package.definitions()?;

    let measured = env.realms(package)?;
    for realm in measured.iter().filter(|r| r.name != "Window") {
        let root = realm.root()?;
        for (name, surface) in &realm.interfaces {
            surface.visit(&definitions, name, root, |_, _| {})?;
        }
    }
    let realm = measured
        .iter()
        .find(|r| r.name == "Window")
        .context("missing Window")?;
    let mut builder = Builder::default();
    let interface::InterfaceTable {
        interfaces,
        by_name,
        template_rows,
        anchors,
    } = builder.interfaces(&definitions, realm)?;
    ensure!(
        builder.globals.len() == capability::GLOBALS.len() && builder.members.len() <= 1_000_000,
        "invalid plan size or globals"
    );
    Ok(ResolvedPlan {
        chromium: package.chromium.clone(),
        strings: builder.strings,
        interfaces,
        by_name,
        members: builder.members,
        setting_ids: builder.setting_ids,
        globals: builder.globals,
        objects: builder.objects,
        template_rows,
        anchors,
    })
}
