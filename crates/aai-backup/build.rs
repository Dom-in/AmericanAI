fn main() {
    // The storage crate's migrations are embedded here too (to describe the
    // running build's schema and to migrate a staged restore forward), so
    // re-embed whenever one is added or changed.
    println!("cargo:rerun-if-changed=../aai-storage/migrations");
}
