//! Owned browser results. No engine handles or ABI storage cross this boundary.
use crate::WebType;

#[derive(Debug, PartialEq)]
pub enum WebResult {
    Undefined,
    Null,
    Boolean(bool),
    Integer(i32),
    Number(f64),
    String(Vec<u16>),
    Node(u64),
    Native(u64),
    Array(Vec<Self>),
    Object(Vec<(Vec<u16>, Self)>),
}
impl WebResult {
    pub fn node(id: u64) -> Self {
        if id == 0 { Self::Null } else { Self::Node(id) }
    }
    pub fn matches(&self, expected: WebType) -> bool {
        use WebType as T;
        match (expected, self) {
            (T::Void, Self::Undefined)
            | (T::Boolean, Self::Boolean(_))
            | (T::Integer, Self::Integer(_))
            | (T::Number, Self::Number(_))
            | (T::String | T::NullableString, Self::String(_))
            | (T::NullableString | T::Node, Self::Null)
            | (T::Node, Self::Node(1..))
            | (T::Native, Self::Native(1..))
            | (T::Object, Self::Object(_))
            | (T::Array, Self::Array(_)) => true,
            (T::StringArray, Self::Array(items)) => {
                items.iter().all(|v| matches!(v, Self::String(_)))
            }
            (T::NodeArray, Self::Array(items)) => {
                items.iter().all(|v| matches!(v, Self::Node(1..)))
            }
            _ => false,
        }
    }
}
