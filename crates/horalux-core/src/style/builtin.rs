//! The built-in styles, embedded at build time from
//! `crates/horalux-core/styles/*.toml` by `build.rs`, in the order given by
//! `styles/order.txt` (styles not listed there follow alphabetically).

include!(concat!(env!("OUT_DIR"), "/builtin_styles.rs"));
