fn main() {
    println!("cargo:rerun-if-changed=macro.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_manifest::embed_manifest_file("macro.manifest")
            .expect("failed to embed the Windows application manifest");
        #[cfg(feature = "hid")]
        build_hid();
    }
}

#[cfg(feature = "hid")]
fn build_hid() {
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
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let data = std::fs::read(out.join("publish/Macro.Hid.exe")).unwrap();
    std::fs::write(out.join("bridge.lzms"), pack(&data)).unwrap();
}

#[cfg(feature = "hid")]
fn pack(data: &[u8]) -> Vec<u8> {
    use windows_sys::Win32::Storage::Compression::*;
    let mut handle = std::ptr::null_mut();
    let mut size = 0;
    // LZMS buffer mode includes the original size and needs no extra runtime.
    unsafe {
        assert_ne!(
            CreateCompressor(COMPRESS_ALGORITHM_LZMS, std::ptr::null(), &mut handle),
            0
        );
        Compress(
            handle,
            data.as_ptr().cast(),
            data.len(),
            std::ptr::null_mut(),
            0,
            &mut size,
        );
        let mut packed = vec![0u8; size];
        let ok = Compress(
            handle,
            data.as_ptr().cast(),
            data.len(),
            packed.as_mut_ptr().cast(),
            size,
            &mut size,
        );
        CloseCompressor(handle);
        assert_ne!(ok, 0, "bridge compression failed");
        packed.truncate(size);
        packed
    }
}
