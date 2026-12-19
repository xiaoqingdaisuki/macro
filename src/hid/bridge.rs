use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Write},
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    ptr::null_mut,
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, SystemTime},
};
use windows_sys::Win32::{
    Foundation::{DuplicateHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::Compression::*,
    System::Threading::{
        CREATE_NO_WINDOW, CreateEventW, EVENT_MODIFY_STATE, GetCurrentProcess,
        WaitForMultipleObjects, WaitForSingleObject,
    },
    UI::Shell::{CSIDL_PROGRAM_FILES, SHGetFolderPathW},
};

const PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/bridge.lzms"));
const START_FAILED: &str = "无法启动 HIDMaestro 组件";

pub fn uninstall() -> io::Result<i32> {
    let mut helper = Bridge::spawn()?;
    if helper.replies.recv_timeout(Duration::from_secs(15)) != Ok(b'P') {
        return Err(io::Error::other(START_FAILED));
    }
    helper.input.take().unwrap().write_all(b"U")?;
    // Uninstallation may take minutes. Never terminate an in-flight removal.
    let result = helper.child.wait()?.code().unwrap_or(1);
    let path = helper._dir.0.clone();
    drop(helper);
    if path.try_exists()? {
        fs::remove_dir_all(path)?;
    }
    Ok(result)
}

fn unpack() -> io::Result<Vec<u8>> {
    let mut handle = null_mut();
    let mut size = 0;
    unsafe {
        if CreateDecompressor(COMPRESS_ALGORITHM_LZMS, std::ptr::null(), &mut handle) == 0 {
            return Err(io::Error::last_os_error());
        }
        Decompress(
            handle,
            PACKED.as_ptr().cast(),
            PACKED.len(),
            null_mut(),
            0,
            &mut size,
        );
        if !(1..=64 * 1024 * 1024).contains(&size) {
            CloseDecompressor(handle);
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = vec![0u8; size];
        let ok = Decompress(
            handle,
            PACKED.as_ptr().cast(),
            PACKED.len(),
            bytes.as_mut_ptr().cast(),
            size,
            &mut size,
        );
        CloseDecompressor(handle);
        if ok == 0 || bytes.len() != size {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(bytes)
    }
}

// The bridge runs elevated. Never load a sibling DLL or reuse a directory in
// a user-writable download/temp location.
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
    ack: OwnedHandle,
    _dir: RunDir,
}
impl Bridge {
    pub(super) fn handle(&self) -> HANDLE {
        self.child.as_raw_handle()
    }
    fn spawn() -> io::Result<Self> {
        let event = unsafe { CreateEventW(null_mut(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let ack = unsafe { OwnedHandle::from_raw_handle(event) };
        let dir = RunDir::create()?;
        let exe = dir.0.join("Macro.Hid.exe");
        fs::write(&exe, unpack()?)?;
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
            // Only the two startup replies need the pipe reader.
            for _ in 0..2 {
                if output.read_exact(&mut byte).is_err() || tx.send(byte[0]).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            input,
            replies,
            ack,
            _dir: dir,
        })
    }

    pub(super) fn open(mouse: bool) -> Result<Self, &'static str> {
        let mut this = Self::spawn().map_err(|_| START_FAILED)?;
        if this.replies.recv_timeout(Duration::from_secs(15)) != Ok(b'P') {
            return Err(START_FAILED);
        }
        // Give only the child a signal-only handle. The child process owns
        // that copy until it exits. No globally named synchronization objects.
        let mut child_event = null_mut();
        if unsafe {
            DuplicateHandle(
                GetCurrentProcess(),
                this.ack.as_raw_handle(),
                this.handle(),
                &mut child_event,
                EVENT_MODIFY_STATE,
                0,
                0,
            )
        } == 0
        {
            return Err(START_FAILED);
        }
        let mut init = [b'I'; 9];
        if mouse {
            init[0] = b'B';
        }
        init[1..].copy_from_slice(&(child_event as u64).to_le_bytes());
        this.input
            .as_mut()
            .unwrap()
            .write_all(&init)
            .map_err(|_| START_FAILED)?;
        match this.replies.recv_timeout(Duration::from_secs(60)) {
            Ok(b'R') => Ok(this),
            Ok(b'N') => Err("已取消安装"),
            Ok(b'S') => Err("系统策略不允许安装 UMDF2 驱动"),
            Ok(b'U') => Err("驱动需要管理员权限"),
            Ok(b'D') => Err("HIDMaestro 驱动安装失败"),
            Ok(b'K') => Err("无法创建 HID 虚拟键盘"),
            Ok(b'M') => Err("无法创建 HID 虚拟鼠标"),
            _ => Err("HIDMaestro 超时或意外退出"),
        }
    }

    // One outstanding report at most. Never retry an ambiguous press.
    pub(super) fn write(&mut self, packet: &[u8], timeout_ms: u32) -> bool {
        self.input
            .as_mut()
            .is_some_and(|pipe| pipe.write_all(packet).is_ok())
            && unsafe {
                let handles = [self.ack.as_raw_handle(), self.handle()];
                WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms) == WAIT_OBJECT_0
            }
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
