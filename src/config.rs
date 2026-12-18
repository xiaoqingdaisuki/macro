use crate::model::Settings;
use std::{
    fs,
    io::{self, Write},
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
pub fn load() -> io::Result<(Settings, bool)> {
    load_at(&path()?)
}
fn load_at(file: &Path) -> io::Result<(Settings, bool)> {
    let backup = file.with_extension("bak");
    match read(file) {
        Ok(s) => Ok((s, false)),
        Err(e) if e.kind() == io::ErrorKind::NotFound && !backup.try_exists()? => {
            Ok((Settings::default(), false))
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::InvalidData
            ) =>
        {
            let s = read(&backup)?;
            if file.try_exists()? {
                let damaged =
                    file.with_extension(format!("damaged-{}-{}", std::process::id(), stamp()));
                if unsafe {
                    MoveFileExW(
                        wide(file).as_ptr(),
                        wide(&damaged).as_ptr(),
                        MOVEFILE_WRITE_THROUGH,
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error());
                }
            }
            replace(file, &serde_json::to_vec(&s)?)?;
            Ok((s, true))
        }
        Err(e) => Err(e),
    }
}
fn read(file: &Path) -> io::Result<Settings> {
    if file.metadata()?.len() > 16 * 1024 * 1024 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let bytes = fs::read(file)?;
    let mut s: Settings = serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData)?;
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
    save_at(&path()?, s)
}
fn save_at(file: &Path, s: &Settings) -> io::Result<()> {
    s.validate().map_err(|_| io::ErrorKind::InvalidData)?;
    fs::create_dir_all(file.parent().unwrap())?;
    let data = serde_json::to_vec(s)?;
    let backup = file.with_extension("bak");
    if file.try_exists()? {
        let previous = read(file)?;
        replace(&backup, &serde_json::to_vec(&previous)?)?;
    } else if !backup.try_exists()? {
        replace(&backup, &data)?;
    }
    replace(file, &data)
}
fn stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
fn replace(file: &Path, data: &[u8]) -> io::Result<()> {
    let tmp = file.with_extension(format!("tmp-{}-{}", std::process::id(), stamp()));
    let mut handle = fs::File::create_new(&tmp)?;
    let result = (|| {
        handle.write_all(data)?;
        handle.sync_all()?;
        drop(handle);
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
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recover_previous_version_keep_corrupt_original_and_reject_bad_backup() {
        let dir =
            std::env::temp_dir().join(format!("macro-config-{}-{}", std::process::id(), stamp()));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("settings.json");
        let mut s = load_at(&file).unwrap().0;
        s.profiles[0].interval = 17;
        save_at(&file, &s).unwrap();
        s.profiles[0].interval = 31;
        save_at(&file, &s).unwrap();
        assert_eq!(load_at(&file).unwrap().0.profiles[0].interval, 31);
        fs::write(&file, b"{").unwrap();
        let (s, recovered) = load_at(&file).unwrap();
        assert!(recovered);
        assert_eq!(s.profiles[0].interval, 17);
        assert!(!load_at(&file).unwrap().1);
        assert!(
            fs::read_dir(&dir)
                .unwrap()
                .any(|e| fs::read(e.unwrap().path()).unwrap() == b"{")
        );
        fs::remove_file(&file).unwrap();
        assert!(load_at(&file).unwrap().1);
        fs::write(&file, b"invalid").unwrap();
        fs::write(file.with_extension("bak"), b"invalid").unwrap();
        assert!(load_at(&file).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"invalid");
        for entry in fs::read_dir(&dir).unwrap() {
            fs::remove_file(entry.unwrap().path()).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }
}
