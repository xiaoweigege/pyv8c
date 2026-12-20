//! Ordinary-data protocol generated from abi/host_abi.h and abi/runtime_abi.h.
//! This does not link or duplicate the Rust core runtime.
include!(concat!(env!("OUT_DIR"), "/protocol.rs"));
