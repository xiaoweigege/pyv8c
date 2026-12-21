//! URL ↔ searchParams associations are local to the bindings session. V8
//! retains the [SameObject] list; holding only the list does not root the URL.
use super::{Action, Arg, Input, Return, Session};
use pyv8c_web::values::{Address, Mode, Params, cursor};

pub(super) fn signature(owner: &str, key: &str, action: Action) -> Option<Input> {
    use Action::*;
    Some(match (owner, key, action) {
        ("URL", "createObjectURL", Static) => Input::Wrapped,
        ("URL", "revokeObjectURL", Static) => Input::Text,
        ("URL", "constructor", Construct) | ("URL", "parse" | "canParse", Static) => {
            Input::OptionalSecond
        }
        ("URL", "origin" | "searchParams", Get) | ("URL", "toJSON" | "toString", Method) => {
            Input::Empty
        }
        (
            "URL",
            "href" | "protocol" | "username" | "password" | "host" | "hostname" | "port"
            | "pathname" | "search" | "hash",
            Get | Set,
        ) => {
            if action == Set {
                Input::Text
            } else {
                Input::Empty
            }
        }
        ("URLSearchParams", "constructor", Construct) => Input::Params,
        ("URLSearchParams", "append" | "set", Method) => Input::TwoTexts,
        ("URLSearchParams", "delete" | "has", Method) => Input::OptionalSecond,
        ("URLSearchParams", "get" | "getAll", Method) => Input::Text,
        ("URLSearchParams", "size", Get)
        | ("URLSearchParams", "sort" | "toString" | "keys" | "entries" | "values", Method) => {
            Input::Empty
        }
        ("URLSearchParams", "forEach", Method) => Input::ForEach,
        _ => return None,
    })
}

fn text(arg: &Arg<'_>) -> Option<String> {
    if let Arg::Text(units) = arg {
        Some(String::from_utf16_lossy(units))
    } else {
        None
    }
}

pub(super) fn execute(
    session: &mut Session,
    owner: &str,
    key: &str,
    action: Action,
    receiver: u64,
    realm: u32,
    args: &[Arg<'_>],
) -> Option<Return> {
    if action == Action::Static {
        match (key, args) {
            ("createObjectURL", [Arg::Handle(id)]) => {
                let blob = pyv8c_web::binary::Blob::get(session.objects.get(id)?)?;
                let timeline = session.timelines.get_mut(&realm)?;
                let document = timeline
                    .window
                    .and_then(|(_, id)| session.services.document_url(id));
                let url = timeline.object_urls.create(document, blob);
                return Some(Return::Text(url.encode_utf16().collect()));
            }
            ("revokeObjectURL", [value]) => {
                session
                    .timelines
                    .get_mut(&realm)?
                    .object_urls
                    .revoke(&text(value)?);
                return Some(Return::Undefined);
            }
            _ => {}
        }
    }
    match owner {
        "URL" => address(session, key, action, receiver, args),
        "URLSearchParams" => params(session, key, receiver, args),
        _ => None,
    }
}

fn address(
    session: &mut Session,
    key: &str,
    action: Action,
    receiver: u64,
    args: &[Arg<'_>],
) -> Option<Return> {
    if matches!(action, Action::Construct | Action::Static) {
        let input = text(args.first()?)?;
        let base = args.get(1).and_then(text);
        let parsed = Address::parse(&input, base.as_deref());
        return Some(match (key, parsed) {
            ("canParse", url) => Return::Boolean(url.is_ok()),
            ("parse", Ok(url)) => Return::Object(session.insert(url.object())),
            ("parse", Err(_)) => Return::Null,
            ("constructor", Ok(url)) => Return::Bind(url.object()),
            ("constructor", Err(reason)) => Return::TypeError(reason),
            _ => return None,
        });
    }
    let url = Address::from_object(session.objects.get_mut(&receiver)?)?;
    if key == "searchParams" {
        if let Some(id) = url.params {
            return Some(Return::SameObject(id));
        }
        let params = url.search_params(receiver);
        let id = session.insert(params);
        Address::from_object(session.objects.get_mut(&receiver)?)?.params = Some(id);
        return Some(Return::SameObject(id));
    }
    if action == Action::Set {
        let id = url.params.unwrap_or_default();
        let [url, params] = session.objects.get_disjoint_mut([&receiver, &id]);
        let url = Address::from_object(url?)?;
        let list = params.and_then(Params::from_object);
        return Some(match url.write(key, &text(args.first()?)?, list) {
            Ok(()) => Return::Undefined,
            Err(reason) => Return::TypeError(reason),
        });
    }
    Some(Return::Text(url.read(key)?))
}

fn init(args: &[Arg<'_>]) -> Option<Params> {
    Some(match args {
        [] => Params::from_query(""),
        [Arg::Text(raw)] => Params::from_query(&String::from_utf16_lossy(raw)),
        [Arg::Pairs, items @ ..] => {
            let (pairs, tail) = items.as_chunks::<2>();
            if !tail.is_empty() {
                return None;
            }
            Params::from_pairs(
                pairs
                    .iter()
                    .map(|[k, v]| Some((text(k)?, text(v)?)))
                    .collect::<Option<_>>()?,
            )
        }
        _ => return None,
    })
}

fn params(session: &mut Session, key: &str, receiver: u64, args: &[Arg<'_>]) -> Option<Return> {
    if key == "constructor" {
        return Some(Return::Bind(init(args)?.object()));
    }
    let list = Params::from_object(session.objects.get_mut(&receiver)?)?;
    let name = || text(args.first()?);
    let value = || text(args.get(1)?);
    Some(match key {
        "size" => Return::Number(list.size() as f64),
        "toString" => Return::Text(list.serialize().encode_utf16().collect()),
        "get" => match list.values(&name()?).next() {
            Some(value) => Return::Text(value.encode_utf16().collect()),
            None => Return::Null,
        },
        "getAll" => Return::Strings(list.values(&name()?).cloned().collect()),
        "has" => {
            let filter = value();
            Return::Boolean(
                list.values(&name()?)
                    .any(|v| filter.as_ref().is_none_or(|f| v == f)),
            )
        }
        "append" | "delete" | "set" | "sort" => {
            match key {
                "append" => list.append(name()?, value()?),
                "delete" => list.delete(&name()?, value().as_deref()),
                "set" => list.set(name()?, value()?),
                _ => list.sort(),
            }
            if let Some(owner) = list.owner {
                let [list, url] = session.objects.get_disjoint_mut([&receiver, &owner]);
                if let Some(url) = url.and_then(Address::from_object) {
                    url.update_query(Params::from_object(list?)?);
                }
            }
            Return::Undefined
        }
        "keys" => Return::Iterator(cursor(Mode::Keys)),
        "values" => Return::Iterator(cursor(Mode::Values)),
        "entries" => Return::Iterator(cursor(Mode::Entries)),
        "forEach" => Return::ForEach(cursor(Mode::Entries)),
        _ => return None,
    })
}
