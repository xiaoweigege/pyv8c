//! Scalar canvas calls. DOM mutations and linking a new context use the
//! service path, so attribute observers and heap edges keep their normal order.
use super::{Action, Arg, Input, Inputs, Return, Session};

pub(super) fn signature(owner: &str, key: &str, action: Action) -> Option<Inputs> {
    use Action::*;
    use Input::*;
    Some(match (owner, key, action) {
        // A PNG encoder has no quality parameter. Use ToBoolean to consume
        // the optional any without running user conversions.
        ("HTMLCanvasElement", "toDataURL", Method) => &[
            Optional(&Text, Some(r#""image/png""#)),
            Optional(&AsAny(&Boolean), None),
        ],
        ("CanvasRenderingContext2D", "canvas" | "fillStyle" | "globalAlpha", Get)
        | ("CanvasRenderingContext2D", "save" | "restore" | "reset", Method) => &[],
        ("CanvasRenderingContext2D", "fillStyle", Set) => &[AsAny(&Text)],
        ("CanvasRenderingContext2D", "globalAlpha", Set) => &[UnrestrictedDouble],
        ("CanvasRenderingContext2D", "fillRect" | "clearRect", Method) => &[UnrestrictedDouble; 4],
        _ => return None,
    })
}

pub(super) fn execute(
    s: &mut Session,
    key: &str,
    action: Action,
    id: u64,
    args: &[Arg<'_>],
) -> Option<Return> {
    use Action::*;
    use Arg::*;
    let previous = s.external_bytes();
    match (key, action, args) {
        ("toDataURL", Method, _) => {
            return Some(Return::Text(
                s.canvas_data_url(id)?.encode_utf16().collect(),
            ));
        }
        ("canvas", Get, _) => return Some(Return::Object(s.context_canvas(id)?)),
        ("fillStyle", Get, _) => {
            return Some(Return::Text(
                s.canvas_surface(id)?.fill_style().encode_utf16().collect(),
            ));
        }
        ("fillStyle", Set, [Text(input)]) => {
            s.canvas_color(id, &String::from_utf16_lossy(input))?
        }
        ("globalAlpha", Get, _) => {
            return Some(Return::Number(s.canvas_surface(id)?.global_alpha()));
        }
        ("globalAlpha", Set, [Number(alpha)]) => s.canvas_surface(id)?.set_global_alpha(*alpha),
        ("fillRect" | "clearRect", Method, [Number(x), Number(y), Number(w), Number(h)]) => {
            s.canvas_rect(id, key == "clearRect", [*x, *y, *w, *h])?
        }
        ("save", Method, _) => s.canvas_save(id)?,
        ("restore", Method, _) => s.canvas_surface(id)?.restore(),
        ("reset", Method, _) => s.canvas_reset(id)?,
        _ => return None,
    }
    let bytes = s.external_bytes();
    Some(if previous == bytes {
        Return::Undefined
    } else {
        Return::ExternalBytes(bytes)
    })
}
