use crate::model::*;
pub const MARKER: usize = 0x4D43524F;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

fn extended(k: Key) -> bool {
    matches!(k,PAD_ENTER|33..=40|44..=46|91..=93|111|144|163|165|166..=183)
}

pub fn label(k: Key) -> String {
    let name = match k {
        1 => "鼠标左键",
        2 => "鼠标右键",
        4 => "鼠标中键",
        5 => "鼠标 4",
        6 => "鼠标 5",
        8 => "Backspace",
        9 => "Tab",
        13 => "Enter",
        PAD_ENTER => "Num Enter",
        19 => "Pause",
        20 => "Caps Lock",
        27 => "Esc",
        32 => "Space",
        33 => "Page Up",
        34 => "Page Down",
        35 => "End",
        36 => "Home",
        37 => "←",
        38 => "↑",
        39 => "→",
        40 => "↓",
        44 => "Print Screen",
        45 => "Insert",
        46 => "Delete",
        48..=57 | 65..=90 => return (k as char).to_string(),
        91 => "左 Win",
        92 => "右 Win",
        96..=105 => return format!("Num {}", k - 96),
        112..=135 => return format!("F{}", k - 111),
        160 => "左 Shift",
        161 => "右 Shift",
        162 => "左 Ctrl",
        163 => "右 Ctrl",
        164 => "左 Alt",
        165 => "右 Alt",
        _ => {
            let mut buf = [0; 64];
            let code = unsafe { MapVirtualKeyW(k.into(), MAPVK_VK_TO_VSC) } as i32;
            let n = unsafe {
                GetKeyNameTextW(
                    (code << 16) | ((extended(k) as i32) << 24),
                    buf.as_mut_ptr(),
                    64,
                )
            };
            return if n > 0 {
                String::from_utf16_lossy(&buf[..n as usize])
            } else {
                format!("VK {k:02X}")
            };
        }
    };
    name.to_string()
}
pub fn shortcut(h: Hotkey) -> String {
    let mut out = String::new();
    for (i, name) in ["Ctrl", "Shift", "Alt", "Win"].iter().enumerate() {
        if h.mods & (1 << i) != 0 {
            out.push_str(name);
            out.push('+')
        }
    }
    out.push_str(&label(h.key));
    out
}

pub fn input(k: Key, down: bool) -> INPUT {
    if mouse(k) {
        let (press, lift, data) = match k {
            1 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
            2 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
            4 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
            _ => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, (k - 4) as u32),
        };
        return INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwExtraInfo: MARKER,
                    mouseData: data,
                    dwFlags: if down { press } else { lift },
                    ..Default::default()
                },
            },
        };
    }
    let vk = if k == PAD_ENTER { 13 } else { k };
    let scan = unsafe { MapVirtualKeyW(vk.into(), MAPVK_VK_TO_VSC) } as u16;
    let mut flags = if down { 0 } else { KEYEVENTF_KEYUP };
    if extended(k) {
        flags |= KEYEVENTF_EXTENDEDKEY
    }
    // Pause and multimedia keys can have multi-byte or unmapped scan codes.
    let use_scan = scan != 0 && !matches!(k, 19 | 44 | 166..=183);
    if use_scan {
        flags |= KEYEVENTF_SCANCODE
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                dwExtraInfo: MARKER,
                wVk: if use_scan { 0 } else { vk.into() },
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encoding() {
        unsafe {
            assert_eq!(input(5, true).Anonymous.mi.mouseData, 1);
            assert_eq!(input(6, false).Anonymous.mi.mouseData, 2);
            assert_eq!(input(6, false).Anonymous.mi.dwFlags, MOUSEEVENTF_XUP);
            assert_ne!(
                input(PAD_ENTER, true).Anonymous.ki.dwFlags & KEYEVENTF_EXTENDEDKEY,
                0
            );
            assert_eq!(
                input(13, true).Anonymous.ki.dwFlags & KEYEVENTF_EXTENDEDKEY,
                0
            );
            for k in 1..=254 {
                if valid(k) && !mouse(k) {
                    assert_ne!(input(k, false).Anonymous.ki.dwFlags & KEYEVENTF_KEYUP, 0);
                }
            }
        }
    }
}
