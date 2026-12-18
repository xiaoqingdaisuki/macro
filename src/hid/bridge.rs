use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    os::windows::{ffi::OsStringExt, io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    ptr::null_mut,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, SystemTime},
};
use windows_sys::Win32::{
    Foundation::{HANDLE, WAIT_TIMEOUT},
    System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject},
    UI::Shell::{CSIDL_PROGRAM_FILES, SHGetFolderPathW},
};

const EXE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/publish/Macro.Hid.exe"));
const START_FAILED: &str = "无法启动 HIDMaestro 组件";

// The bridge runs elevated. Never load a sibling DLL or reuse a directory in
// a user-writable download/temp location, including for .NET bundle files.
struct RunDir(PathBuf);
impl RunDir {
    fn create() -> io::Result<Self> {
        let mut path = [0; 260];
        if unsafe {
            SHGetFolderPathW(
                null_mut(),
                CSIDL_PROGRAM_FILES as i32,
                null_mut(),
                0,
                path.as_mut_ptr(),
            )
        } != 0
        {
            return Err(io::Error::other("Program Files unavailable"));
        }
        let len = path.iter().position(|&c| c == 0).unwrap_or(path.len());
        let parent = PathBuf::from(OsString::from_wide(&path[..len]));
        if !parent.is_absolute() {
            return Err(io::Error::other("invalid Program Files path"));
        }
        let time = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default();
        let dir = parent.join(format!(
            "Macro.Hid-{}-{}",
            std::process::id(),
            time.as_nanos()
        ));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}
impl Drop for RunDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) struct Bridge {
    child: Child,
    input: Option<ChildStdin>,
    replies: Receiver<u8>,
    _dir: RunDir,
}
impl Bridge {
    pub(super) fn handle(&self) -> HANDLE {
        self.child.as_raw_handle()
    }
    fn spawn() -> io::Result<Self> {
        let dir = RunDir::create()?;
        let exe = dir.0.join("Macro.Hid.exe");
        fs::write(&exe, EXE)?;
        let mut command = Command::new(exe);
        for (name, _) in std::env::vars_os() {
            let key = name.to_string_lossy().to_ascii_uppercase();
            if ["DOTNET_", "CORECLR_", "COMPLUS_", "HIDMAESTRO_"]
                .iter()
                .any(|prefix| key.starts_with(prefix))
            {
                command.env_remove(name);
            }
        }
        let mut child = command
            .current_dir(&dir.0)
            .env("DOTNET_BUNDLE_EXTRACT_BASE_DIR", &dir.0)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take();
        let mut output = child.stdout.take().unwrap();
        let (tx, replies) = mpsc::channel();
        thread::spawn(move || {
            let mut byte = [0];
            while output.read_exact(&mut byte).is_ok() && tx.send(byte[0]).is_ok() {}
        });
        Ok(Self {
            child,
            input,
            replies,
            _dir: dir,
        })
    }

    pub(super) fn open() -> Result<Self, &'static str> {
        let mut this = Self::spawn().map_err(|_| START_FAILED)?;
        if this.replies.recv_timeout(Duration::from_secs(15)) != Ok(b'P') {
            return Err(START_FAILED);
        }
        this.input
            .as_mut()
            .unwrap()
            .write_all(b"I")
            .map_err(|_| START_FAILED)?;
        match this.replies.recv_timeout(Duration::from_secs(60)) {
            Ok(b'R') => Ok(this),
            Ok(b'S') => Err("系统策略不允许安装 UMDF2 驱动"),
            Ok(b'U') => Err("驱动需要管理员权限"),
            Ok(b'D') => Err("HIDMaestro 驱动安装失败"),
            Ok(b'K') => Err("无法创建 HID 虚拟键盘"),
            Ok(b'M') => Err("无法创建 HID 虚拟鼠标"),
            _ => Err("HIDMaestro 超时或意外退出"),
        }
    }

    // One outstanding report at most. Never retry an ambiguous press.
    pub(super) fn write(&mut self, packet: &[u8]) -> bool {
        self.input
            .as_mut()
            .is_some_and(|pipe| pipe.write_all(packet).is_ok())
            && self.replies.recv_timeout(Duration::from_millis(400)) == Ok(b'A')
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        drop(self.input.take());
        if unsafe { WaitForSingleObject(self.handle(), 3000) } == WAIT_TIMEOUT {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_sdk_builds_both_profiles_without_installing_a_driver() {
        // Non-admin builders cannot extract to Program Files.
        if unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() } == 0 {
            return;
        }
        let bridge = Bridge::spawn().unwrap();
        let path = bridge._dir.0.clone();
        assert_eq!(
            bridge.replies.recv_timeout(Duration::from_secs(10)),
            Ok(b'P')
        );
        drop(bridge);
        assert!(!path.exists());
    }
}
