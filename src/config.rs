use crate::model::Settings;
use std::{
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

fn path() -> io::Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?;
    Ok(PathBuf::from(base)
        .join(env!("CARGO_PKG_NAME"))
        .join("settings.json"))
}
pub fn load() -> io::Result<Settings> {
    let file = path()?;
    if !file.try_exists()? {
        return Ok(Settings::default());
    }
    if file.metadata()?.len() > 16 * 1024 * 1024 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let s: Settings = serde_json::from_slice(&fs::read(file)?)?;
    s.validate().map_err(|_| io::ErrorKind::InvalidData)?;
    Ok(s)
}
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
pub fn save(s: &Settings) -> io::Result<()> {
    let file = path()?;
    fs::create_dir_all(file.parent().unwrap())?;
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(s)?)?;
    if unsafe {
        MoveFileExW(
            wide(&tmp).as_ptr(),
            wide(&file).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
