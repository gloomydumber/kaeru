//! The engine: notes, the rule that decides what a note means, the grouping
//! of notes into tabs, and the user's options. It never calls the OS, so that
//! every decision can be tested with made-up input.

pub mod config;
pub mod note;
pub mod remember;
pub mod rules;
pub mod tabs;
