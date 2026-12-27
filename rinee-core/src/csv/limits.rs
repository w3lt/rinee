//! The limits on CSV data, in one place. They are provisional until
//! release builds measure them. Nothing is ever cut short to fit one:
//! what is past a limit is an error.

/// The most bytes a file may have. The backend's read stops past it;
/// [`parse`](super::parse) checks it too.
pub const MAX_BYTES: usize = 4 << 20;
/// The most rows a file may have after its header.
pub const MAX_ROWS: usize = 10_000;
/// The most columns a file may have.
pub const MAX_COLUMNS: usize = 256;
