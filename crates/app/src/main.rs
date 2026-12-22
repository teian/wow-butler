//! `wow_butler` binary entry point.
//!
//! The GPUI application is wired up in the milestone 0 spike; for now this
//! skeleton only proves the workspace layout and one-way crate dependencies
//! build. Only this crate may depend on GPUI/gpui-kit.

fn main() {
    println!(
        "WoW Butler {} (Rust workspace bootstrap)",
        env!("CARGO_PKG_VERSION")
    );
}
