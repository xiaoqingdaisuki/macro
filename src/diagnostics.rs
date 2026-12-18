use std::cell::RefCell;
use windows_sys::Win32::{
    Foundation::*, Security::*, System::Threading::*,
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

#[derive(Default, Clone)]
pub struct Report {
    pub target: String,
    pub source: &'static str,
    pub raw: u64,
    pub devices: u32,
    pub triggers: u64,
    pub accepted: u64,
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
    if r.pid != 0 {
        r.target = describe(r.pid);
    }
    r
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
pub fn uses_virtual_digits(id: u32) -> bool {
    if id == 0 {
        return false;
    }
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return false;
        }
        let mut path = [0u16; 512];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        ok != 0
            && String::from_utf16_lossy(&path[..len as usize])
                .rsplit('\\')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case("JX3ClientX64.exe"))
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
            let mut token = std::ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) != 0 {
                let mut elevation = TOKEN_ELEVATION::default();
                if GetTokenInformation(
                    token,
                    TokenElevation,
                    (&raw mut elevation).cast(),
                    size_of::<TOKEN_ELEVATION>() as u32,
                    &mut len,
                ) != 0
                {
                    level = if elevation.TokenIsElevated != 0 {
                        "已提升"
                    } else {
                        "未提升"
                    };
                }
                CloseHandle(token);
            }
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
        assert!(!describe(std::process::id()).contains("权限未知"));
    }
}
