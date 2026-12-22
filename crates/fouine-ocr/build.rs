fn main() {
    // Vision fait partie du système : rien à chercher à côté.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") { return }
    // Dawn est une bibliothèque à part : on la cherche à côté du programme, comme PDFium.
    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN:$ORIGIN/../lib/fouine");
    println!("cargo:rerun-if-changed=build.rs");
}
