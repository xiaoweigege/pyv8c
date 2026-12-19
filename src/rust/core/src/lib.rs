//! Native runtime module surface.
// Validate integer tags before constructing a Rust enum from external data.
macro_rules! command_tags {
    ($name:ident:$ty:ty { $($item:ident=$number:literal),+ $(,)? }) => {
        #[repr($ty)]
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub(crate) enum $name { $($item=$number),+ }
        impl TryFrom<$ty> for $name {
            type Error=crate::error::ErrorCode;
            fn try_from(value:$ty)->std::result::Result<Self,Self::Error>{
                match value { $($number=>Ok(Self::$item),)+ _=>Err(crate::error::ErrorCode::InvalidArgument) }
            }
        }
    }
}
pub(crate) mod abi;
mod browser;
pub(crate) mod dom;
pub(crate) mod error;
pub(crate) mod events;
mod fetch;
pub(crate) mod loading;
pub(crate) mod navigation;
pub(crate) mod resources;
pub(crate) mod runtime;
pub(crate) mod scheduler;
#[cfg(any(test, feature = "test-probes"))]
mod test_support;
pub(crate) use runtime::Runtime;

// Native integration tests bypass the production Rust host client.
#[cfg(feature = "test-probes")]
#[unsafe(no_mangle)]
pub extern "C" fn pyv8c_test_window_plan() -> pyv8c_idl::WindowPlan<'static> {
    test_plan().view()
}
#[cfg(feature = "test-probes")]
fn test_plan() -> &'static std::sync::Arc<pyv8c_idl::ResolvedPlan> {
    static PLAN: std::sync::LazyLock<std::sync::Arc<pyv8c_idl::ResolvedPlan>> =
        std::sync::LazyLock::new(|| {
            let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../idls");
            let version = include_str!("../../../../idls/default.txt").trim();
            pyv8c_idl::ResolvedPlan::load(dir.join(format!("{version}.zip"))).unwrap()
        });
    &PLAN
}

pub(crate) use pyv8c_idl::{Receiver, WebOperation, WebResult};
