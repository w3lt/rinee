//! The limits on CSV data, in one place. In a release build, a document at
//! the limits on tables exports in 0.5 s, or 2.2 s with all its text in one
//! cell. Nothing is ever cut short to fit a limit: what is past one is an
//! error.

/// The most bytes a file may have. The backend's read stops past it;
/// [`parse`](super::parse) checks it too.
pub const MAX_BYTES: usize = 4 << 20;
/// The most rows a file may have after its header.
pub const MAX_ROWS: usize = 10_000;
/// The most columns a file may have.
pub const MAX_COLUMNS: usize = 256;
/// The most distinct files a document draws from, missing and malformed
/// ones included: each costs an opening, whatever it holds.
pub const MAX_SOURCES: usize = 256;
/// The most bytes a document's distinct files may have in all.
pub const MAX_SOURCE_BYTES: usize = 32 << 20;
/// The most cells a table draws from a file, its header's among them.
pub const MAX_TABLE_CELLS: usize = 20_000;
/// The most cells a document's tables draw from files in all.
pub const MAX_DOCUMENT_CELLS: usize = 100_000;
/// The most bytes of text those cells may hold in all.
pub const MAX_DOCUMENT_TEXT: usize = 1 << 20;
