#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebType {
    Node,
    Native,
    String,
    NullableString,
    StringArray,
    NodeArray,
    Array,
    Object,
    Number,
    Boolean,
    Integer,
    Void,
}
