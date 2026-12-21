use super::{Action, Arg, Input, Return, Session};
use pyv8c_web::encoding::{self, TextDecoder};

pub(super) fn signature(owner: &str, key: &str, action: Action) -> Option<Input> {
    Some(match (owner, key, action) {
        ("Window", "atob" | "btoa", Action::Method) => Input::Text,
        ("TextDecoder", "constructor", Action::Construct) => Input::Decoder,
        ("TextDecoder", "decode", Action::Method) => Input::Decode,
        ("TextEncoder", "encode", Action::Method) => Input::OptionalText,
        ("TextEncoder", "encodeInto", Action::Method) => Input::EncodeInto,
        ("TextEncoder", "constructor", Action::Construct)
        | ("TextEncoder", "encoding", Action::Get)
        | ("TextDecoder", "encoding" | "fatal" | "ignoreBOM", Action::Get) => Input::Empty,
        _ => return None,
    })
}

pub(super) fn execute(
    session: &mut Session,
    owner: &str,
    key: &str,
    _action: Action,
    receiver: u64,
    args: &[Arg<'_>],
) -> Option<Return> {
    Some(match (owner, key, args) {
        ("Window", "atob", [Arg::Text(text)]) => match encoding::atob(text) {
            Some(s) => Return::Text(s),
            None => Return::Exception(
                "InvalidCharacterError",
                "The string is not correctly encoded.",
            ),
        },
        ("Window", "btoa", [Arg::Text(text)]) => match encoding::btoa(text) {
            Some(s) => Return::Text(s),
            None => Return::Exception(
                "InvalidCharacterError",
                "The string contains characters outside of the Latin1 range.",
            ),
        },
        ("TextEncoder", "constructor", []) => Return::Bind(encoding::encoder()),
        ("TextEncoder", "encoding", []) => Return::Text("utf-8".encode_utf16().collect()),
        ("TextEncoder", "encode", [Arg::Text(text)]) => Return::Bytes(encoding::encode(text)),
        ("TextEncoder", "encodeInto", [Arg::Text(text), Arg::Number(capacity)]) => {
            let (read, bytes) = encoding::encode_into(text, *capacity as usize);
            Return::Encoded { read, bytes }
        }
        (
            "TextDecoder",
            "constructor",
            [Arg::Text(label), Arg::Boolean(fatal), Arg::Boolean(ignore)],
        ) => match TextDecoder::create(label, *fatal, *ignore) {
            Some(decoder) => Return::Bind(decoder),
            None => Return::RangeError("The encoding label provided is invalid."),
        },
        ("TextDecoder", _, _) => {
            let decoder = TextDecoder::get(session.objects.get_mut(&receiver)?)?;
            match (key, args) {
                ("encoding", []) => Return::Text(decoder.name().encode_utf16().collect()),
                ("fatal", []) => Return::Boolean(decoder.fatal),
                ("ignoreBOM", []) => Return::Boolean(decoder.ignore_bom),
                ("decode", [Arg::Bytes(bytes), Arg::Boolean(stream)]) => {
                    match decoder.decode(bytes, *stream) {
                        Some(text) => Return::Text(text),
                        None => Return::TypeError("The encoded data was not valid."),
                    }
                }
                _ => return None,
            }
        }
        _ => return None,
    })
}
