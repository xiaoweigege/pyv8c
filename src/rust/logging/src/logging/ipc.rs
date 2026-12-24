//! Shared protocol, host publisher and independent writer have separate owners.
mod protocol;
mod publisher;
mod writer;
pub(super) use publisher::ProcessWriter;
pub use writer::writer_main;
