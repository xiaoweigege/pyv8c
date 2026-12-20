// Shared declaration grammar. Build scripts consume metadata only. In core the
// same declarations expand into arms of the exhaustive WebOperation match.
include!("node.rs");
include!("character_data.rs");
include!("response.rs");
include!("element.rs");

macro_rules! web_members {
    ($($rest:tt)*) => {
        response_members! { [element_members, node_members, character_data_members, members] ; $($rest)* }
    };
}

macro_rules! members {
    ([] $( $owner:literal ($dom:ident, $id:ident, $effects:ident) {
        properties {
            $( $key:literal $get:ident = $gid:literal -> $ty:ident $read:block
               $(set $set:ident = $sid:literal ($val:ident: $input:ident) $write:block)? )*
        }
        methods {
            $( $name:literal $method:ident = $mid:literal ($($arg:ident: $kind:ident),*)
                -> $result:ident $access:ident $body:block )*
        }
    })+ ; $($rest:tt)*) => {
        emit_members! {
            [$( $( $get = $gid Element, $( $set = $sid Element, )? )* )+]
            [$( $( $method = $mid Element [$owner] $name ($(Parameter::$kind),*) -> $result => $access, )* )+]
            [$( $( (&[$owner], $key, BindingOp::$get, ResultKind::$ty,
                member_setter!($($set, $input)?)), )* )+]
            [$( ($dom, $id, $effects) {
                $( $get() Read => $read, $( $set($val) Write => $write, )? )*
                $( $method($($arg),*) $access => $body, )*
            } )+]
            $($rest)*
        }
    };
}
