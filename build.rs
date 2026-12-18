fn main() {
    println!("cargo:rerun-if-changed=macro.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_manifest::embed_manifest_file("macro.manifest")
            .expect("failed to embed the Windows application manifest");
        println!("cargo:rerun-if-changed=hid");
        println!("cargo:rerun-if-env-changed=HIDMAESTRO_ARCHIVE");
        if let Some(archive) = std::env::var_os("HIDMAESTRO_ARCHIVE") {
            println!("cargo:rerun-if-changed={}", archive.to_string_lossy());
        }
        let status = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-File", "hid/build.ps1"])
            .status()
            .expect("could not start the HIDMaestro build");
        assert!(status.success(), "could not publish the HIDMaestro bridge");
    }
}
