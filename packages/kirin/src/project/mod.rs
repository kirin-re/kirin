//! Open projects, their files, and their knowledge.
//!
//! `files` opens, saves, and closes project files. `knowledge` edits the knowledge of open
//! projects. `cleanup` deletes the working copies of closed projects off the UI thread.

pub mod cleanup;
pub mod files;
pub mod knowledge;
