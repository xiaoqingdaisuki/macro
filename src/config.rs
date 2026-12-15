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
    let bytes = fs::read(file)?;
    let mut s: Settings = serde_json::from_slice(&bytes)?;
    // Earlier versions populated every empty slot with a 50 ms default.
    if bytes.windows(9).any(|w| w == b"\"trigger\"") {
        for p in &mut s.profiles {
            if p.rows.is_empty() && p.interval == 50 {
                p.interval = 5
            }
            let mut seen = Vec::new();
            for row in &mut p.rows {
                if row.enabled
                    && let Some(h) = row.hotkey()
                {
                    if seen.contains(&h) {
                        row.enabled = false
                    } else {
                        seen.push(h)
                    }
                }
            }
        }
    }
    if !bytes.windows(10).any(|w| w == b"\"controls\"") {
        for p in &mut s.profiles {
            if p.rows.is_empty() {
                p.hold = false;
                p.simultaneous = true;
                p.interval = 5
            }
        }
        // Keep existing bindings usable if an older profile already uses F3 or F4.
        for i in 0..2 {
            let taken = |h| {
                s.profiles
                    .iter()
                    .flat_map(|p| &p.rows)
                    .any(|r| r.enabled && r.hotkey() == Some(h))
            };
            let mut h = s.controls[i];
            if taken(h) {
                for mods in 1..=15 {
                    h.mods = mods;
                    if !taken(h) {
                        break;
                    }
                }
                s.controls[i] = h;
            }
        }
    }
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
