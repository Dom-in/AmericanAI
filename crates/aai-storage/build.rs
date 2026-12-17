fn main() {
    // Re-embed migrations when files are added or changed.
    println!("cargo:rerun-if-changed=migrations");
}
