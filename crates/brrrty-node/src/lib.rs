//! Runs an Eleventy site's JavaScript data files in the site's own Node.
//!
//! One Node process per build runs a worker module embedded in this crate.
//! Brrrty sends it JSON requests on stdin; it answers on stdout with framed
//! replies, the values encoded exactly (see `worker/encode.mjs`) or
//! refused.

mod client;
pub mod decode;
mod find;
mod held;
mod replay;
mod size;
mod source_file;
pub mod stack;
mod walk_memo;
mod wire;
mod write_log;

pub use client::{RunMode, Waiting, Worker, WorkerError, encode, harmless_methods, stop_all};
pub use decode::decode;
pub use find::{AskedNode, MIN_NODE, NodeInfo, NodeMissing, ask_node, find_node, parse_version};
pub use size::note_output;
pub use walk_memo::{CACHE_FOLDERS, LOCKFILES, cache_folder, identity, stamp, write_whole};
pub use write_log::log_writes;

/// The worker's value encoding, as JavaScript source.
pub const ENCODE_SOURCE: &str = include_str!("worker/encode.mjs");
