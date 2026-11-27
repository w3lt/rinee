//! rinee-core: the document model, parser, editing engine and Typst export.

pub mod ast;
pub mod block;
pub mod buffer;
pub mod color;
pub mod edit;
pub mod export;
pub mod find;
pub mod highlight;
pub mod html;
pub mod inline;
pub mod locale;
pub mod outline;
pub mod refs;
pub mod templates;
pub mod typst;

pub use block::parse;
pub use buffer::{Buffer, EditKind, Selection};
pub use color::Color;
pub use typst::to_typst;
