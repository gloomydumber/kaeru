//! The engine: notes, and the rule that decides what a note means. It never
//! calls the OS, so that every decision can be tested with made-up input.

pub mod note;
pub mod rules;
