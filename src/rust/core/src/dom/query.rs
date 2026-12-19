use super::*;
impl Dom {
    // Batch 1 supports exactly one simple tag, #id or .class selector. Complex
    // selectors are explicitly rejected until the selector slice is implemented.
    pub fn query(&self, root: u64, selector: &[u16], by_id: bool) -> Result<u64> {
        let selector = String::from_utf16(selector).map_err(|_| SYNTAX)?;
        let text = selector.trim();
        if !by_id
            && (text.is_empty()
                || !text
                    .chars()
                    .all(|c| c.is_alphanumeric() || "#._-".contains(c)))
        {
            return Err(SYNTAX);
        }
        let wanted = if by_id {
            Some(selector.as_str())
        } else {
            text.strip_prefix('#')
        }
        .map(|v| v.encode_utf16().collect::<Vec<_>>());
        let mut work: Vec<u64> = self.node(root)?.children.iter().rev().copied().collect();
        while let Some(id) = work.pop() {
            let node = self.node(id)?;
            let matches = if let Some(wanted) = &wanted {
                !wanted.is_empty() && node.attrs.get("id").is_some_and(|v| v == wanted)
            } else if let Some(class) = text.strip_prefix('.') {
                node.attrs.get("class").is_some_and(|v| {
                    String::from_utf16_lossy(v)
                        .split_ascii_whitespace()
                        .any(|s| s == class)
                })
            } else {
                node.name.eq_ignore_ascii_case(text)
            };
            if matches {
                return Ok(id);
            }
            work.extend(node.children.iter().rev());
        }
        Ok(0)
    }
}
