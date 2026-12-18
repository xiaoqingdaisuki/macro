use std::cell::RefCell;
use windows_sys::Win32::{
    Foundation::*, Security::*, System::Threading::*,
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

#[derive(Default, Clone)]
pub struct Report {
    pub build: u32,
    pub timer: &'static str,
    pub hotkey_errors: [u32; 2],
    pub input_error: Option<u32>,
    pub target: String,
    pub source: &'static str,
    pub raw: u64,
    pub devices: u32,
    pub triggers: u64,
    pub accepted: u64,
    pub system: u64,
    pub rejected: u64,
    pub duplicates: u64,
    pub recoveries: u64,
    pub release_failures: u64,
    pub stop: &'static str,
    pub pid: u32,
}

// Worker-local counters. The UI requests a snapshot only when opening diagnostics.
thread_local! { static REPORT: RefCell<Report> = RefCell::default(); }
pub fn update(f: impl FnOnce(&mut Report)) {
    REPORT.with_borrow_mut(f);
}
pub fn snapshot() -> Report {
    let mut r = REPORT.with_borrow(Clone::clone);
    r.build = windows_build();
    if r.pid != 0 {
        r.target = describe(r.pid);
    }
    r
}
fn windows_build() -> u32 {
    use windows_sys::{Win32::System::Registry::*, core::w};
    let mut text = [0u16; 32];
    let mut len = size_of_val(&text) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if status != 0 {
        return 0;
    }
    String::from_utf16_lossy(&text)
        .trim_end_matches('\0')
        .parse()
        .unwrap_or(0)
}
impl Report {
    pub fn fault(&self) -> Option<String> {
        if self.build != 0 && self.build < 17134 {
            return Some("旧版 Windows，可能不支持高精度计时".into());
        }
        if let Some(code) = self.input_error {
            return Some(if code == 0 {
                "最近提交不完整，系统未提供原因".into()
            } else {
                format!("最近输入提交失败 · Windows {code}")
            });
        }
        let [a, b] = self.hotkey_errors;
        let which = match (a != 0, b != 0) {
            (false, false) => return None,
            (true, true) => "启停",
            (true, false) => "启用",
            _ => "停止",
        };
        let code = if a != 0 { a } else { b };
        Some(if code == ERROR_HOTKEY_ALREADY_REGISTERED {
            format!("{which}热键被占用，已保留按键监听")
        } else {
            format!("{which}热键注册失败 · Windows {code}")
        })
    }
}
pub fn pid(window: usize) -> u32 {
    let mut id = 0;
    if window != 0 {
        unsafe {
            GetWindowThreadProcessId(window as HWND, &mut id);
        }
    }
    id
}
pub fn changed(previous: u32, current: u32) -> &'static str {
    if current == 0 {
        "前台窗口丢失"
    } else if previous == current {
        "同进程窗口切换"
    } else {
        "切换到其他程序"
    }
}
// Compare integrity RIDs only when the user requests diagnostics. No process
// memory access or permission changes are needed.
fn integrity(process: HANDLE) -> Option<u32> {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut buffer = [0usize; 32];
        let mut len = 0;
        let ok = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            size_of_val(&buffer) as u32,
            &mut len,
        );
        CloseHandle(token);
        if ok == 0 {
            return None;
        }
        let label = &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let sid = label.Label.Sid;
        if sid.is_null() || IsValidSid(sid) == 0 {
            return None;
        }
        let index = (*GetSidSubAuthorityCount(sid)).checked_sub(1)?;
        Some(*GetSidSubAuthority(sid, index.into()))
    }
}
fn comparison(own: Option<u32>, target: Option<u32>) -> &'static str {
    match (own, target) {
        (Some(a), Some(b)) if a < b => "目标权限更高",
        (Some(a), Some(b)) if a > b => "目标权限更低",
        (Some(_), Some(_)) => "权限同级",
        _ => "权限未知",
    }
}
fn describe(id: u32) -> String {
    let mut name = format!("PID {id}");
    let mut level = "权限未知";
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if !process.is_null() {
            let mut path = [0u16; 512];
            let mut len = path.len() as u32;
            if QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0 {
                let file = String::from_utf16_lossy(&path[..len as usize]);
                name = file
                    .rsplit('\\')
                    .next()
                    .unwrap_or(&file)
                    .trim_end_matches(".exe")
                    .chars()
                    .take(14)
                    .collect();
            }
            level = comparison(integrity(GetCurrentProcess()), integrity(process));
            CloseHandle(process);
        }
    }
    format!("{name} · {level}")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn focus_changes_and_process_query() {
        assert_eq!(changed(12, 12), "同进程窗口切换");
        assert_eq!(changed(12, 13), "切换到其他程序");
        assert_eq!(changed(12, 0), "前台窗口丢失");
        assert!(describe(std::process::id()).contains("权限同级"));
        assert_eq!(comparison(Some(8192), Some(12288)), "目标权限更高");
        assert_eq!(comparison(Some(12288), Some(8192)), "目标权限更低");
        assert_eq!(comparison(None, None), "权限未知");
    }
}
