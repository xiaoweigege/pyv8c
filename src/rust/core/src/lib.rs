//! Browser services independent of V8, Python and Web IDL.
mod cookies;
mod document;
mod network;
mod request;

pub use anyhow::Error as HttpError;
pub use document::{Document, Node, Script};
pub use network::{Cancel, Session};
pub use pyv8c_web::environment::Environment;
pub use request::{Hook, Request, Response};
