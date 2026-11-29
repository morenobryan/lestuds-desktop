//! Error types for domain operations.

use std::fmt;

/// Errors that can occur when constructing an [`Item`](crate::Item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemError {
    /// The item has no URL, but its medium requires one.
    UrlRequired,
    /// The title was empty or only whitespace.
    EmptyTitle,
}

impl fmt::Display for ItemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UrlRequired => f.write_str("URL is required for this medium"),
            Self::EmptyTitle => f.write_str("title must not be blank"),
        }
    }
}

impl std::error::Error for ItemError {}
