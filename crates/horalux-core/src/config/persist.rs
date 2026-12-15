//! Saving the configuration without destroying the user's comments and
//! layout (`toml_edit`), atomically (write a temporary file, then rename).
//!
//! Owned by the daemon/CLI work stream; see `docs/dev/ARCHITECTURE.md`.
