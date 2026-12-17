fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut resource = winresource::WindowsResource::new();
    resource
        .set("ProductName", "老情按键")
        .set("FileDescription", "Windows 键鼠连发和宏录制工具")
        .set("OriginalFilename", "老情按键.exe")
        .set("InternalName", "老情按键")
        .set("CompanyName", "唯满侠-墙纸")
        .set("LegalCopyright", "Copyright (c) 唯满侠-墙纸")
        .compile()
        .expect("failed to compile Windows version resources");
}
