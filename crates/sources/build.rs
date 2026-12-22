fn main() {
    // option_env! embeds the key when present; make credential changes trigger
    // a rebuild even when no Rust source file changed.
    println!("cargo:rerun-if-env-changed=CURSEFORGE_API_KEY");
}
