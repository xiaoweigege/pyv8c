//! Small host-independent values for proving iterator and Promise ownership.
use crate::Object;

type Params = Vec<(String, String)>;
struct Cursor {
    mode: Mode,
    index: usize,
}
#[derive(Clone, Copy)]
pub enum Mode {
    Keys,
    Values,
    Entries,
}

pub enum Item<'a> {
    Single(&'a str),
    Pair(&'a str, &'a str),
    End,
}

pub fn params(text: &[u16]) -> Object {
    let input = String::from_utf16_lossy(text);
    let input = input.strip_prefix('?').unwrap_or(&input);
    let pairs: Params = form_urlencoded::parse(input.as_bytes())
        .into_owned()
        .collect();
    Object::new("URLSearchParams", None, pairs)
}

pub fn append(object: &mut Object, name: String, value: String) -> Option<()> {
    object
        .borrow::<Params>("URLSearchParams")?
        .push((name, value));
    Some(())
}
pub fn delete(object: &mut Object, name: &str, value: Option<&str>) -> Option<()> {
    object
        .borrow::<Params>("URLSearchParams")?
        .retain(|(key, entry)| key != name || value.is_some_and(|filter| filter != entry));
    Some(())
}
pub fn size(object: &Object) -> Option<usize> {
    Some(object.data.downcast_ref::<Params>()?.len())
}
pub fn serialize(object: &Object) -> Option<String> {
    let params = object.data.downcast_ref::<Params>()?;
    Some(
        form_urlencoded::Serializer::new(String::new())
            .extend_pairs(params)
            .finish(),
    )
}
pub fn cursor(mode: Mode) -> Object {
    Object::new("URLSearchParams Iterator", None, Cursor { mode, index: 0 })
}
pub fn next<'a>(source: &'a Object, iterator: &mut Object) -> Option<Item<'a>> {
    let pairs = source.data.downcast_ref::<Params>()?;
    let cursor = iterator.borrow::<Cursor>("URLSearchParams Iterator")?;
    let Some((key, value)) = pairs.get(cursor.index) else {
        return Some(Item::End);
    };
    cursor.index += 1;
    Some(match cursor.mode {
        Mode::Entries => Item::Pair(key, value),
        Mode::Keys => Item::Single(key),
        Mode::Values => Item::Single(value),
    })
}

/// The native text operation owns its bytes independently of the JS wrapper.
pub fn blob(bytes: Vec<u8>) -> Object {
    Object::new("Blob", None, bytes)
}
pub fn blob_text(source: &Object) -> Option<Vec<u16>> {
    let bytes = source.data.downcast_ref::<Vec<u8>>()?;
    Some(
        String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
            .encode_utf16()
            .collect(),
    )
}
pub fn blob_size(source: &Object) -> Option<usize> {
    Some(source.data.downcast_ref::<Vec<u8>>()?.len())
}
