//! HIDMaestro owns the devices. Rust owns the complete state of each report.
mod bridge;
pub use bridge::uninstall;

use crate::model::{Action, Key, PAD_ENTER, Settings, mouse};
use std::{cell::RefCell, ptr::null_mut, rc::Rc, thread, time::Duration};
use windows_sys::Win32::{
    Devices::HumanInterfaceDevice::{HIDD_ATTRIBUTES, HidD_GetAttributes},
    Foundation::*,
    Storage::FileSystem::*,
    UI::Input::{KeyboardAndMouse::*, *},
};

pub type Shared = Rc<RefCell<Driver>>;
pub type Handles = [usize; 2];

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Starting,
    Active,
    System(&'static str),
}

// A Raw Input path can be HID#HIDCLASS without VID/PID. Query the collection
// with zero access, since Windows owns the keyboard and mouse exclusively.
fn attributes(device: HANDLE) -> Option<HIDD_ATTRIBUTES> {
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    unsafe {
        let n = GetRawInputDeviceInfoW(device, RIDI_DEVICENAME, path.as_mut_ptr().cast(), &mut len);
        if n == 0 || n as usize >= path.len() {
            return None;
        }
        let file = CreateFileW(
            path.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null_mut(),
            OPEN_EXISTING,
            0,
            null_mut(),
        );
        if file == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut info = HIDD_ATTRIBUTES {
            Size: size_of::<HIDD_ATTRIBUTES>() as u32,
            ..Default::default()
        };
        let result = HidD_GetAttributes(file, &mut info);
        CloseHandle(file);
        (result != 0).then_some(info)
    }
}

pub fn needs_mouse(settings: &Settings) -> bool {
    settings.profiles[settings.selected].rows.iter().any(|row| {
        row.enabled
            && match &row.action {
                Action::Tap(key) => mouse(*key),
                Action::Macro(events) => events.iter().any(|event| mouse(event.key)),
            }
    })
}

fn find_devices(with_mouse: bool) -> Option<Handles> {
    let mut count = 0;
    let size = size_of::<RAWINPUTDEVICELIST>() as u32;
    if unsafe { GetRawInputDeviceList(null_mut(), &mut count, size) } != 0 {
        return None;
    }
    let mut devices = vec![RAWINPUTDEVICELIST::default(); count as usize];
    let n = unsafe { GetRawInputDeviceList(devices.as_mut_ptr(), &mut count, size) };
    let mut ids = [0; 2];
    for d in devices.get(..n as usize)? {
        if !with_mouse && d.dwType == RIM_TYPEMOUSE {
            continue;
        }
        if !matches!(d.dwType, RIM_TYPEKEYBOARD | RIM_TYPEMOUSE) {
            continue;
        }
        if let Some(a) = attributes(d.hDevice)
            && a.VendorID == 0xBEEF
            && matches!(
                (d.dwType, a.ProductID),
                (RIM_TYPEKEYBOARD, 0x4D01) | (RIM_TYPEMOUSE, 0x4D02)
            )
        {
            let id = &mut ids[d.dwType as usize];
            if *id != 0 {
                return None; // Ambiguous identity: never risk a feedback loop.
            }
            *id = d.hDevice as usize;
        }
    }
    (ids[RIM_TYPEKEYBOARD as usize] != 0 && (!with_mouse || ids[RIM_TYPEMOUSE as usize] != 0))
        .then_some(ids)
}

// Preserve the active layout's physical positions for text keys. The table
// maps PC set-1 make codes to USB Keyboard/Keypad usages.
fn text_usage(scan: u32) -> u8 {
    match scan {
        0x02..=0x0B => 0x1e + (scan - 2) as u8,
        0x0c => 0x2d,
        0x0d => 0x2e,
        0x10..=0x19 => b"QWERTYUIOP"[scan as usize - 0x10] - b'A' + 4,
        0x1a => 0x2f,
        0x1b => 0x30,
        0x1e..=0x26 => b"ASDFGHJKL"[scan as usize - 0x1e] - b'A' + 4,
        0x27..=0x29 => 0x33 + (scan - 0x27) as u8,
        0x2b => 0x31,
        0x2c..=0x32 => b"ZXCVBNM"[scan as usize - 0x2c] - b'A' + 4,
        0x33..=0x35 => 0x36 + (scan - 0x33) as u8,
        0x56 => 0x64,
        _ => 0,
    }
}

fn usage(key: Key) -> u8 {
    match key {
        1 | 2 => key,
        4..=6 => 1 << (key - 2),
        8 => 0x2a,
        9 => 0x2b,
        12 => 0x5d,
        13 => 0x28,
        PAD_ENTER => 0x58,
        19 => 0x48,
        20 => 0x39,
        27 => 0x29,
        32 => 0x2c,
        33..=40 => [0x4b, 0x4e, 0x4d, 0x4a, 0x50, 0x52, 0x4f, 0x51][key as usize - 33],
        44 => 0x46,
        45 => 0x49,
        46 => 0x4c,
        48..=57 | 65..=90 | 186..=192 | 219..=223 | 226 => {
            text_usage(unsafe { MapVirtualKeyW(key.into(), MAPVK_VK_TO_VSC) })
        }
        91 => 0xe3,
        92 => 0xe7,
        93 => 0x65,
        96 => 0x62,
        97..=105 => 0x59 + (key - 97),
        106 => 0x55,
        107 => 0x57,
        109 => 0x56,
        110 => 0x63,
        111 => 0x54,
        112..=123 => 0x3a + (key - 112),
        124..=135 => 0x68 + (key - 124),
        144 => 0x53,
        145 => 0x47,
        160..=165 => [0xe1, 0xe5, 0xe0, 0xe4, 0xe2, 0xe6][key as usize - 160],
        _ => 0, // Unsupported usages retain the existing Win32 path.
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    keyboard: [u8; 30],
    buttons: [u8; 2],
}
impl State {
    fn change(&mut self, pointer: bool, code: u8, down: bool) {
        let (byte, mask) = if pointer {
            self.buttons[0] = 2;
            (&mut self.buttons[1], code)
        } else {
            self.keyboard[0] = 1;
            let offset = if code >= 0xe0 {
                1
            } else {
                2 + (code / 8) as usize
            };
            (&mut self.keyboard[offset], 1 << (code % 8))
        };
        if down {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }
    }

    // Coalesce simultaneous keys, never a press and release from the same step.
    fn submit(
        &mut self,
        codes: &[u8; 256],
        edges: &[(Key, bool)],
        send: impl FnOnce(&[u8]) -> bool,
    ) -> usize {
        let (key, down) = edges[0];
        let pointer = mouse(key);
        let mut next = *self;
        let mut n = 0;
        for &(k, d) in edges {
            let code = codes[k as usize];
            if mouse(k) != pointer || d != down || code == 0 {
                break;
            }
            next.change(pointer, code, d);
            n += 1;
        }
        if n == 0
            || !send(if pointer {
                &next.buttons
            } else {
                &next.keyboard
            })
        {
            return 0;
        }
        *self = next;
        n
    }
}

pub struct Driver {
    bridge: bridge::Bridge,
    codes: [u8; 256],
    state: State,
    pub failed: bool,
    pub handles: Handles,
}

impl Driver {
    pub fn process(&self) -> HANDLE {
        self.bridge.handle()
    }

    pub fn open(with_mouse: bool) -> Result<Self, &'static str> {
        let bridge = bridge::Bridge::open(with_mouse)?;
        let handles = Self::wait_devices(with_mouse)?;
        Ok(Self {
            bridge,
            codes: std::array::from_fn(|i| usage(i as Key)),
            state: State::default(),
            failed: false,
            handles,
        })
    }
    fn wait_devices(with_mouse: bool) -> Result<Handles, &'static str> {
        for _ in 0..30 {
            if let Some(handles) = find_devices(with_mouse) {
                return Ok(handles);
            }
            thread::sleep(Duration::from_millis(50));
        }
        Err("无法识别 HIDMaestro 输入设备")
    }
    pub fn connected(&self) -> bool {
        find_devices(self.handles[RIM_TYPEMOUSE as usize] != 0) == Some(self.handles)
    }
    // Called only at configuration/cycle boundaries, never in the input loop.
    pub fn prepare(&mut self, settings: &Settings) -> Result<Handles, &'static str> {
        if self.handles[RIM_TYPEMOUSE as usize] == 0 && needs_mouse(settings) {
            if !self.bridge.write(b"M\0", 5000) {
                return Err("无法创建 HID 虚拟鼠标");
            }
            let handles = Self::wait_devices(true)?;
            if handles[RIM_TYPEKEYBOARD as usize] != self.handles[RIM_TYPEKEYBOARD as usize] {
                return Err("HID 键盘已断开");
            }
            self.handles = handles;
        }
        Ok(self.handles)
    }

    pub fn supports(&self, key: Key) -> bool {
        self.codes[key as usize] != 0
    }

    pub fn submit(&mut self, edges: &[(Key, bool)]) -> usize {
        if self.failed {
            return 0;
        }
        let sent = self
            .state
            .submit(&self.codes, edges, |bytes| self.bridge.write(bytes, 400));
        self.failed = sent == 0;
        sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mouse_is_only_needed_for_enabled_output_in_the_active_profile() {
        use crate::model::{Event, Row};
        let mut settings = Settings::default();
        settings.profiles[1].rows.push(Row {
            enabled: true,
            action: Action::Tap(6),
            binding: None,
        });
        assert!(!needs_mouse(&settings));
        settings.selected = 1;
        assert!(needs_mouse(&settings));
        settings.profiles[1].rows[0].enabled = false;
        assert!(!needs_mouse(&settings));
        settings.profiles[1].rows.push(Row {
            enabled: true,
            action: Action::Macro(
                [true, false]
                    .map(|down| Event {
                        key: 1,
                        down,
                        ms: 5,
                    })
                    .into(),
            ),
            binding: None,
        });
        assert!(needs_mouse(&settings));
    }

    #[test]
    fn main_keypad_and_extended_positions_stay_distinct() {
        assert_eq!((usage(13), usage(PAD_ENTER)), (0x28, 0x58));
        assert_eq!((usage(37), usage(100)), (0x50, 0x5c));
        assert_eq!((usage(162), usage(163)), (0xe0, 0xe4));
        assert_eq!((usage(112), usage(135)), (0x3a, 0x73));
        assert_eq!((text_usage(2), text_usage(11)), (0x1e, 0x27));
        assert_eq!((text_usage(0x1e), text_usage(0x2c)), (4, 29));
        assert_eq!(usage(0xe7), 0);
    }

    #[test]
    fn chord_preserves_modifiers_and_more_than_six_keys() {
        let codes = std::array::from_fn(|i| usage(i as Key));
        let mut state = State::default();
        let mut edges = vec![(162, true), (161, true)];
        edges.extend((112..=123).map(|k| (k, true)));
        edges.push((115, false));
        assert_eq!(
            state.submit(&codes, &edges, |p| {
                assert_eq!(&p[..2], &[1, 0x21]);
                assert_eq!(p[2..].iter().map(|v| v.count_ones()).sum::<u32>(), 12);
                true
            }),
            14
        );
        assert_eq!(state.submit(&codes, &edges[14..], |_| true), 1);
        assert_eq!(state.keyboard[1], 0x21);
        assert_eq!(state.keyboard[2 + 0x3d / 8] & (1 << 5), 0);
        let release: Vec<_> = edges[..14].iter().map(|&(k, _)| (k, false)).collect();
        assert_eq!(state.submit(&codes, &release, |_| true), 14);
        assert_eq!(state.keyboard[1..], [0; 29]);
    }

    #[test]
    fn one_millisecond_taps_keep_both_reports_and_mouse_buttons_are_independent() {
        let codes = std::array::from_fn(|i| usage(i as Key));
        let mut state = State::default();
        let mut edges = &[
            (135, true),
            (135, false),
            (1, true),
            (6, true),
            (1, false),
            (6, false),
        ][..];
        let mut packets = Vec::new();
        while !edges.is_empty() {
            let n = state.submit(&codes, edges, |packet| {
                packets.push(packet.to_vec());
                true
            });
            assert!(n > 0);
            edges = &edges[n..];
        }
        assert_eq!(packets[0][2 + 0x73 / 8], 1 << 3);
        assert_eq!(packets[1][1..], [0; 29]);
        assert_eq!(&packets[2..], &[[2, 17], [2, 0]]);
        assert_eq!([1, 2, 4, 5, 6].map(usage), [1, 2, 4, 8, 16]);
    }

    #[test]
    fn rejected_report_never_changes_state_or_consumes_later_edges() {
        let codes = std::array::from_fn(|i| usage(i as Key));
        let mut state = State::default();
        assert_eq!(
            state.submit(&codes, &[(112, true), (173, true)], |_| true),
            1
        );
        let before = state.keyboard;
        assert_eq!(state.submit(&codes, &[(112, false)], |_| false), 0);
        assert_eq!(state.keyboard, before);
        assert_eq!(state.submit(&codes, &[(173, true)], |_| unreachable!()), 0);
    }
}
