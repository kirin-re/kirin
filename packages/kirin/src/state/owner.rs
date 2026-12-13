//! Ownership of entries in Kirin's registries (RFC 0002, RFC 0010).
//!
//! Commands, menu contributions, panel kinds, and preferences pages each record their [`Owner`]
//! so disabling or reloading an extension removes every contribution it registered without
//! restarting Kirin.

/// Owner of a registry entry.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Owner {
    /// Built-in entry provided by Kirin itself.
    Kirin,
    /// Entry provided by the extension with this manifest ID.
    Extension(String),
}
