use super::*;
impl Dom {
    pub fn attr(&self, id: u64, name: &[u16]) -> Result<Option<Vec<u16>>> {
        Ok(self
            .node(id)?
            .attrs
            .get(
                &String::from_utf16(name)
                    .map_err(|_| INVALID_CHARACTER)?
                    .to_ascii_lowercase(),
            )
            .cloned())
    }

    pub fn set_attr(&mut self, id: u64, name: &[u16], value: Option<&[u16]>) -> Result<bool> {
        let name = checked_name(name)?.to_ascii_lowercase();
        let src = name == "src";
        let node = self.nodes.get_mut(&id).ok_or(5)?;
        if node.kind != 1 {
            return Err(HIERARCHY);
        }
        if name == "async" && value.is_some() {
            node.force_async = false;
        }
        let old = if let Some(value) = value {
            node.attrs.insert(name.clone(), value.to_vec())
        } else {
            node.attrs.shift_remove(&name)
        };
        if value.is_some() || old.is_some() {
            self.notify(Mutation {
                kind: 2,
                nodes: [id, 0, 0, 0, 0],
                name: name.encode_utf16().collect(),
            });
        }
        Ok(src)
    }
}
