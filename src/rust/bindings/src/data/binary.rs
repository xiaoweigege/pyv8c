use super::result::Read;
use super::{Action, Arg, Input, Return, Session};
use pyv8c_web::binary::{Blob, BlobBuilder, File};

pub(super) fn signature(owner: &str, key: &str, action: Action) -> Option<Input> {
    Some(match (owner, key, action) {
        ("Blob", "constructor", Action::Construct) => Input::Blob,
        ("File", "constructor", Action::Construct) => Input::File,
        ("Blob", "slice", Action::Method) => Input::Slice,
        ("Blob", "size" | "type", Action::Get)
        | ("Blob", "text" | "arrayBuffer" | "bytes", Action::Method)
        | (
            "File",
            "name" | "lastModified" | "lastModifiedDate" | "webkitRelativePath",
            Action::Get,
        ) => Input::Empty,
        _ => return None,
    })
}

fn optional_number(arg: &Arg<'_>) -> Option<Option<f64>> {
    match arg {
        Arg::Number(n) => Some(Some(*n)),
        Arg::Missing => Some(None),
        _ => None,
    }
}

fn construct(session: &Session, owner: &str, args: &[Arg<'_>]) -> Option<Return> {
    let [
        parts @ ..,
        name,
        Arg::Boolean(native),
        Arg::Text(mime),
        modified,
    ] = args
    else {
        return None;
    };
    let mut builder = BlobBuilder::new(*native);
    let file = match (owner, name) {
        ("File", Arg::Text(name)) => Some(File::new(name, optional_number(modified)?)),
        ("Blob", Arg::Missing) => None,
        _ => return None,
    };
    for part in parts {
        match part {
            Arg::Text(text) => builder.push_text(text),
            Arg::Bytes(bytes) => builder.push_bytes(bytes),
            Arg::Handle(id) => builder.push_bytes(Blob::get(session.objects.get(id)?)?.bytes()),
            _ => return None,
        }
    }
    Some(Return::Bind(builder.finish(mime, file).into_object()))
}

pub(super) fn execute(
    session: &mut Session,
    owner: &str,
    key: &str,
    action: Action,
    receiver: u64,
    args: &[Arg<'_>],
) -> Option<Return> {
    if action == Action::Construct {
        return construct(session, owner, args);
    }
    let blob = Blob::get(session.objects.get(&receiver)?)?;
    Some(match (key, args) {
        ("size", []) => Return::Number(blob.bytes().len() as f64),
        ("type", []) => Return::Text(blob.mime().encode_utf16().collect()),
        ("name", []) => Return::Text(blob.file()?.name.encode_utf16().collect()),
        ("lastModified", []) => Return::Number(blob.file()?.last_modified as f64),
        ("lastModifiedDate", []) => Return::Date(blob.file()?.last_modified as f64),
        ("webkitRelativePath", []) if blob.file().is_some() => Return::Text(Vec::new()),
        ("slice", [start, end, Arg::Text(mime)]) => {
            let slice = blob.slice(
                optional_number(start)?.unwrap_or(0.0),
                optional_number(end)?.unwrap_or(f64::INFINITY),
                mime,
            );
            Return::Object(session.insert(slice.into_object()))
        }
        ("text", []) => Return::Deferred(Read::Text(blob.clone())),
        ("arrayBuffer", []) => Return::Deferred(Read::Buffer(blob.clone())),
        ("bytes", []) => Return::Deferred(Read::Bytes(blob.clone())),
        _ => return None,
    })
}
