//! The text being edited. Nothing here knows about pixels or windows.
//!
//! - `document`: the lines, the caret, the selection and the undo history.
//! - `markdown`: the syntax, parsed line by line.
//! - `formatting`: editing commands that know about markdown (bold, lists, links…).
pub mod document;
pub mod formatting;
pub mod markdown;

pub use document::{Document, EditKind, Position};
