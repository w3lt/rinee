//! rinee-core: the document model, parser, editing engine and Typst export.

pub mod ast;
pub mod buffer;
pub mod color;
pub mod inline;

pub use buffer::{Buffer, EditKind, Selection};
pub use color::Color;
