fn main() {
    // Dawn est une bibliothèque à part : on la cherche à côté du programme, comme PDFium.
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN:$ORIGIN/../lib/fouine");
    println!("cargo:rerun-if-changed=build.rs");
}
