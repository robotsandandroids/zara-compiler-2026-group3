//! Shared types used across the Zara compiler.

/// A position in a source file.
#[derive(PartialEq, Eq, Hash, Debug, Clone, Copy)]
pub struct Location {
    pub row: u32,
    pub col: u32,
}
