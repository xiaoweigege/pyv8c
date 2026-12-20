//! Shared status protocol for Runtime, lifecycle and DOM boundaries.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ErrorCode {
    Ok = 0,
    InvalidArgument = 1,
    Overflow = 2,
    WrongThread = 3,
    Closed = 4,
    UnknownObject = 5,
    InvalidCharacter = 6,
    HierarchyRequest = 7,
    NotFound = 8,
    Syntax = 9,
    NotSupported = 10,
    StaleDocument = 11,
    Pending = 12,
    AlreadySettled = 13,
    TimedOut = 14,
    ProviderFailure = 15,
    Panic = 255,
}
