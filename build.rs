fn main() {
    println!("cargo:rerun-if-changed=macro.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_manifest::embed_manifest_file("macro.manifest")
            .expect("failed to embed the Windows application manifest");
    }
}
