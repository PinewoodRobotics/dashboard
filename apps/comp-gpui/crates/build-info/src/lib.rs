//! The commit this binary was built from, kept in its own crate so that a new commit rebuilds
//! only this and what links it.

include!(concat!(env!("OUT_DIR"), "/build_info.rs"));
