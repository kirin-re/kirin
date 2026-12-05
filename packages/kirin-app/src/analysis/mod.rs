//! Derived facts, which may be rebuilt: opening a program and its analysis
//! cache (`open`), decoding known functions in the background (`decode`),
//! typing data from loader evidence and accesses (`data`), and writing
//! signature files from named functions (`signatures`).
pub mod data;
pub mod decode;
pub mod open;
pub mod signatures;
