use crate::model::*;
use std::{cell::RefCell, collections::VecDeque, ptr::null_mut};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
};
use windows_sys::Win32::{
    Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    Add,
    Trigger,
    Control(usize),
    Record,
}

pub enum Signal {
    Enable(bool, bool),
    Trigger(usize, usize),
    Release(Key, u8),
    Emergency,
    Disconnected,
    DriverLost,
    Recover,
    Cancel,
    Captured(Capture, Hotkey),
    Record(Key, bool, u32),
}

struct Router {
    window: usize,
    controls: Option<[Hotkey; 2]>,
    armed: bool,
    hid: bool,
    bindings: [Option<Hotkey>; MAX_ROWS],
    watched: [bool; 256],
    capture: Option<Capture>,
    physical: [bool; 256],
    last_hook: [Option<u32>; 256],
    last_hook_up: [Option<u32>; 256],
    missed: u8,
    last_control: Option<(u32, bool)>,
    source: &'static str,
    suppressed: [bool; 256],
    triggered: [bool; 256],
    suspect_up: [bool; 256],
    pending: VecDeque<Signal>,
}

impl Default for Router {
    fn default() -> Self {
        Self {
            window: 0,
            controls: None,
            armed: false,
            hid: false,
            bindings: [None; MAX_ROWS],
            watched: [false; 256],
            capture: None,
            physical: [false; 256],
            last_hook: [None; 256],
            last_hook_up: [None; 256],
            missed: 0,
            last_control: None,
            source: "键鼠钩子",
            suppressed: [false; 256],
            triggered: [false; 256],
            suspect_up: [false; 256],
            pending: VecDeque::new(),
        }
    }
}
impl Router {
    fn control(&mut self, time: u32, on: bool, background: bool) {
        // WM_HOTKEY is prioritized ahead of older WM_INPUT messages.
        // At equal timestamps a stop takes precedence over a start.
        if let Some((last, was_on)) = self.last_control {
            let age = last.wrapping_sub(time);
            if (1..60_000).contains(&age) || (age == 0 && (!was_on || on)) {
                crate::diagnostics::update(|r| r.duplicates += 1);
                return;
            }
        }
        self.last_control = Some((time, on));
        if on {
            crate::diagnostics::update(|r| r.source = self.source);
        }
        self.armed = on;
        self.pending.push_back(Signal::Enable(on, background));
    }
    fn mods(&self) -> u8 {
        [91, 92, 160, 161, 162, 163, 164, 165]
            .into_iter()
            .filter(|k| self.physical[*k as usize])
            .fold(0, |m, k| m | modifier(k))
    }
    fn route(&mut self, k: Key, down: bool, time: u32, foreground: usize, inside: bool) -> bool {
        let i = k as usize;
        if std::mem::replace(&mut self.physical[i], down) == down {
            if self.watched[i] {
                crate::diagnostics::update(|r| r.duplicates += 1);
            }
            return self.suppressed[i];
        }
        let prior = std::mem::take(&mut self.suppressed[i]);
        self.suspect_up[i] = false;
        let mods = self.mods();
        let triggered = std::mem::take(&mut self.triggered[i]);
        if !down && (triggered || prior || modifier(k) != 0) {
            self.pending.push_back(Signal::Release(k, mods))
        }
        if down && k == F12 && mods & 5 == 5 {
            self.capture = None;
            self.armed = false;
            self.last_control = Some((time, false));
            self.pending.push_back(Signal::Emergency);
            self.suppressed[i] = true;
            return true;
        }
        if let Some(mode) = self.capture {
            if foreground != self.window || (mouse(k) && down && !inside) {
                self.capture = None;
                self.pending.push_back(Signal::Cancel);
                return prior;
            }
            if !down && !prior {
                return false;
            }
            self.suppressed[i] = down;
            let signal = match mode {
                Capture::Record | Capture::Control(_) if k == ESC && down => Signal::Cancel,

                Capture::Record => {
                    self.pending.push_back(Signal::Record(k, down, time));
                    return true;
                }
                Capture::Add if down => Signal::Captured(mode, Hotkey { key: k, mods: 0 }),
                Capture::Trigger | Capture::Control(_)
                    if (modifier(k) == 0 && down) || (modifier(k) != 0 && !down) =>
                {
                    Signal::Captured(
                        mode,
                        Hotkey {
                            key: k,
                            mods: mods & !modifier(k),
                        },
                    )
                }
                _ => return true,
            };
            self.capture = None;
            self.pending.push_back(signal);
            return true;
        }
        if down
            && let Some(keys) = self.controls
            && let Some(index) = keys.iter().position(|h| h.hits(k, mods))
        {
            // The next physical key can arrive before the worker drains this queue.
            self.control(
                time,
                index == 0,
                foreground != 0 && foreground != self.window,
            );
            self.suppressed[i] = true;
            return true;
        }
        if !self.armed
            || !down
            || foreground == self.window
            || foreground == 0
            || mouse(k) && !inside
        {
            return prior;
        }
        if let Some(slot) = self
            .bindings
            .iter()
            .position(|h| h.is_some_and(|h| h.hits(k, mods)))
        {
            self.pending.push_back(Signal::Trigger(slot, foreground));
        } else {
            return false;
        }
        // Track release for hold mode without consuming the original input.
        self.triggered[i] = true;
        false
    }
}

thread_local! {static ROUTER:RefCell<Router>=RefCell::new(Router::default());}
// Message-only window on the hook thread. No polling or UI-thread forwarding.
pub struct RawDevices {
    hwnd: HWND,
    observed: Vec<usize>,
    buttons: bool,
}
impl RawDevices {
    pub fn new() -> Option<Self> {
        use windows_sys::Win32::UI::Input::*;
        unsafe {
            let hwnd = CreateWindowExW(
                0,
                windows_sys::core::w!("STATIC"),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            if hwnd.is_null() {
                return None;
            }
            let device = RAWINPUTDEVICE {
                usUsagePage: 1,
                usUsage: 6,
                dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
                hwndTarget: hwnd,
            };
            if RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) == 0 {
                DestroyWindow(hwnd);
                return None;
            }
            Some(Self {
                hwnd,
                observed: Vec::new(),
                buttons: false,
            })
        }
    }
    // A keyboard-only profile should not wake up for every mouse movement.
    pub fn watch_buttons(&mut self, needed: bool) -> bool {
        use windows_sys::Win32::UI::Input::*;
        if self.buttons == needed {
            return true;
        }
        let device = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: if needed {
                RIDEV_INPUTSINK | RIDEV_DEVNOTIFY
            } else {
                RIDEV_REMOVE
            },
            hwndTarget: if needed { self.hwnd } else { null_mut() },
        };
        if unsafe { RegisterRawInputDevices(&device, 1, size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
            return false;
        }
        self.buttons = needed;
        true
    }
    pub fn read(&mut self, msg: &MSG, own: Option<crate::hid::Handles>) {
        use windows_sys::Win32::UI::Input::*;
        if msg.hwnd != self.hwnd {
            return;
        }
        if msg.message == WM_INPUT_DEVICE_CHANGE {
            if own.is_some_and(|ids| ids.contains(&(msg.lParam as usize))) {
                if msg.wParam == GIDC_REMOVAL as usize {
                    ROUTER.with_borrow_mut(|r| r.pending.push_back(Signal::DriverLost));
                }
                return;
            }
            if msg.wParam == GIDC_ARRIVAL as usize {
                ROUTER.with_borrow_mut(|r| {
                    r.last_hook.fill(None);
                    r.last_hook_up.fill(None);
                    r.missed = 0;
                    if r.capture.is_none() && !r.armed {
                        r.physical[8..].fill(false);
                        r.triggered[8..].fill(false);
                        r.suppressed[8..].fill(false);
                    }
                });
            }
            if msg.wParam == GIDC_REMOVAL as usize && self.observed.contains(&(msg.lParam as usize))
            {
                self.observed
                    .retain(|&device| device != msg.lParam as usize);
                ROUTER.with_borrow_mut(|r| {
                    r.physical.fill(false);
                    r.suppressed.fill(false);
                    r.triggered.fill(false);
                    r.last_control = Some((msg.time, false));
                    if r.armed || r.capture.is_some() {
                        r.armed = false;
                        r.capture = None;
                        r.pending.push_back(Signal::Disconnected);
                    }
                });
            }
            return;
        }
        let mut data = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let header = size_of::<RAWINPUTHEADER>() as u32;
        let n = unsafe {
            GetRawInputData(
                msg.lParam as _,
                RID_INPUT,
                (&raw mut data).cast(),
                &mut size,
                header,
            )
        };
        if n == u32::MAX
            || n < header
            || data.header.hDevice.is_null()
            || own.is_some_and(|ids| ids.contains(&(data.header.hDevice as usize)))
        {
            return;
        }
        if data.header.dwType == RIM_TYPEMOUSE
            && own.is_some()
            && n >= header + size_of::<RAWMOUSE>() as u32
        {
            let mouse = unsafe { data.data.mouse };
            let flags = unsafe { mouse.Anonymous.Anonymous.usButtonFlags } & 0x3ff;
            if flags != 0 && mouse.ulExtraInformation != crate::input::MARKER as u32 {
                let device = data.header.hDevice as usize;
                if !self.observed.contains(&device) {
                    self.observed.push(device);
                }
                let mut pt = POINT::default();
                let fg = unsafe { GetForegroundWindow() };
                let inside = unsafe {
                    GetCursorPos(&mut pt) != 0 && GetAncestor(WindowFromPoint(pt), GA_ROOT) == fg
                };
                ROUTER.with_borrow_mut(|r| r.raw_buttons(flags, msg.time, fg as usize, inside));
            }
            return;
        }
        if data.header.dwType != RIM_TYPEKEYBOARD || n < header + size_of::<RAWKEYBOARD>() as u32 {
            return;
        }
        let key = unsafe { data.data.keyboard };
        if key.ExtraInformation == crate::input::MARKER as u32 || key.MakeCode == 0xff {
            return;
        }
        let device = data.header.hDevice;
        if !self.observed.contains(&(device as usize)) {
            let mut bytes = size_of::<RID_DEVICE_INFO>() as u32;
            let mut info = RID_DEVICE_INFO {
                cbSize: bytes,
                ..Default::default()
            };
            let read = unsafe {
                GetRawInputDeviceInfoW(device, RIDI_DEVICEINFO, (&raw mut info).cast(), &mut bytes)
            };
            if read == u32::MAX
                || read < size_of::<RID_DEVICE_INFO>() as u32
                || info.dwType != RIM_TYPEKEYBOARD
            {
                return;
            }
            self.observed.push(device as usize);
            crate::diagnostics::update(|r| r.devices += 1);
        }
        crate::diagnostics::update(|r| r.raw += 1);
        let k = match key.VKey {
            13 if key.Flags as u32 & RI_KEY_E0 != 0 => PAD_ENTER,
            16 => {
                if key.MakeCode == 54 {
                    161
                } else {
                    160
                }
            }
            17 => 162 + (key.Flags as u32 & RI_KEY_E0 != 0) as u8,
            18 => 164 + (key.Flags as u32 & RI_KEY_E0 != 0) as u8,
            8..=254 => key.VKey as Key,
            _ => return,
        };
        // Never feed the recorder or replay a transition already seen by the hook.
        let down = key.Flags as u32 & RI_KEY_BREAK == 0;
        ROUTER.with_borrow_mut(|r| {
            r.raw_key(k, down, msg.time, || unsafe {
                GetForegroundWindow() as usize
            })
        });
    }
}
impl Router {
    fn raw_buttons(&mut self, mut flags: u16, time: u32, foreground: usize, inside: bool) {
        if self.capture.is_some() || self.controls.is_none() {
            return;
        }
        while flags != 0 {
            let bit = flags.trailing_zeros() as usize;
            flags &= flags - 1;
            let k = [1, 2, 4, 5, 6][bit / 2];
            if self.watched[k as usize] || self.physical[k as usize] {
                self.source = "Raw Input";
                self.route(k, bit.is_multiple_of(2), time, foreground, inside);
                self.source = "键鼠钩子";
            }
        }
    }
    fn raw_key(&mut self, k: Key, down: bool, time: u32, foreground: impl FnOnce() -> usize) {
        let i = k as usize;
        let adding = self.capture == Some(Capture::Add);
        if (!adding
            && (self.capture.is_some()
                || self.controls.is_none()
                || (!self.watched[i] && !self.physical[i])))
            || !valid(k)
        {
            return;
        }
        // Low-level hooks have no device ID. With virtual hardware live, the
        // filtered Raw Input stream is authoritative outside the recorder.
        if self.hid && !adding {
            self.source = "Raw Input";
            self.route(k, down, time, foreground(), true);
            self.source = "键鼠钩子";
            return;
        }
        // A queued raw message can arrive after a newer hook transition.
        if self.last_hook[i].is_some_and(|last| {
            let age = last.wrapping_sub(time);
            // An old release and a new press can share a millisecond. Do not
            // let a delayed copy of that release cancel the new hold.
            (1..60_000).contains(&age) || (age == 0 && (down || self.last_hook_up[i] == Some(time)))
        }) || self.physical[i] == down
        {
            crate::diagnostics::update(|r| r.duplicates += 1);
            return;
        }
        // Only count independent, watched transitions without a hook callback.
        if !adding && down {
            self.missed += 1;
            if self.missed >= 3 {
                self.missed = 0;
                self.pending.push_back(Signal::Recover);
            }
        }
        let fg = foreground();
        if adding && fg != self.window {
            return;
        }
        self.source = "Raw Input";
        self.route(k, down, time, fg, true);
        self.source = "键鼠钩子";
    }
}
impl Drop for RawDevices {
    fn drop(&mut self) {
        use windows_sys::Win32::UI::Input::*;
        let devices = [6, 2].map(|usage| RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: usage,
            dwFlags: RIDEV_REMOVE,
            hwndTarget: null_mut(),
        });
        unsafe {
            RegisterRawInputDevices(
                devices.as_ptr(),
                1 + self.buttons as u32,
                size_of::<RAWINPUTDEVICE>() as u32,
            );
            DestroyWindow(self.hwnd);
        }
    }
}
pub fn next() -> Option<Signal> {
    ROUTER.with_borrow_mut(|r| r.pending.pop_front())
}
pub fn physically_held(k: Key) -> bool {
    ROUTER.with_borrow(|r| r.physical[k as usize] && !r.suppressed[k as usize])
}
// Query outside the router borrow: a Windows call may dispatch hook callbacks.
// Only infer a missing release when the OS state isn't our own simulated up.
pub fn reconcile(k: Key) -> Option<Signal> {
    if k == PAD_ENTER || !physically_held(k) {
        return None;
    }
    let up =
        unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(k.into()) } >= 0;
    ROUTER.with_borrow_mut(|r| r.check_release(k, up))
}
impl Router {
    fn check_release(&mut self, k: Key, up: bool) -> Option<Signal> {
        let i = k as usize;
        if !self.physical[i] || self.suppressed[i] || self.capture.is_some() {
            return None;
        }
        if !std::mem::replace(&mut self.suspect_up[i], up) || !up {
            return None;
        }
        self.physical[i] = false;
        self.triggered[i] = false;
        self.suspect_up[i] = false;
        Some(Signal::Release(k, self.mods()))
    }
}
#[cfg(test)]
pub fn simulate_physical(k: Key, down: bool) {
    ROUTER.with_borrow_mut(|r| r.physical[k as usize] = down);
}
pub fn queue_hotkey(time: u32, on: bool, background: bool) {
    ROUTER.with_borrow_mut(|r| {
        r.source = "系统热键";
        r.control(time, on, background);
        r.source = "键鼠钩子";
    });
}

fn dispatch(k: Key, down: bool, time: u32, pt: Option<POINT>) -> bool {
    if !valid(k) {
        return false;
    }
    // Avoid querying the foreground window for unrelated keystrokes.
    if ROUTER
        .with_borrow(|r| r.capture.is_none() && !r.watched[k as usize] && !r.physical[k as usize])
    {
        return false;
    }
    let fg = unsafe { GetForegroundWindow() } as usize;
    let inside =
        pt.is_none_or(|pt| unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) } as usize == fg);
    // Only the designated capture area consumes left clicks. Modal controls stay clickable.
    if k == 1 && down && inside && ROUTER.with_borrow(|r| r.capture.is_some() && r.window == fg) {
        let mut point = pt.unwrap();
        unsafe {
            windows_sys::Win32::Graphics::Gdi::ScreenToClient(fg as HWND, &mut point);
            let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(fg as HWND).max(1) as i32;
            if !ROUTER.with_borrow(|r| {
                r.capture
                    .is_some_and(|c| crate::view::in_pad(c, point.x * 96 / dpi, point.y * 96 / dpi))
            }) {
                return false;
            }
        }
    }
    let (handled, wake) = ROUTER.with_borrow_mut(|r| {
        let empty = r.pending.is_empty();
        if pt.is_none() {
            r.missed = 0;
            r.last_hook[k as usize] = Some(time);
            if !down {
                r.last_hook_up[k as usize] = Some(time);
            }
        }
        let handled = r.route(k, down, time, fg, inside);
        (handled, empty && !r.pending.is_empty())
    });
    // A hook is a sent callback, not a queued MSG. Explicitly wake an idle pump.
    if wake {
        unsafe {
            PostThreadMessageW(
                windows_sys::Win32::System::Threading::GetCurrentThreadId(),
                WM_APP,
                0,
                0,
            );
        }
    }
    handled
}

// These low-level callbacks run on the installing thread. Never do I/O or send
// synthetic events inside them. Ignore injected traffic, including our own.
unsafe extern "system" fn keyboard(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n == HC_ACTION as i32 {
        let e = unsafe { &*(l as *const KBDLLHOOKSTRUCT) };
        if e.flags & LLKHF_INJECTED == 0 {
            let k = if e.vkCode == 13 && e.flags & LLKHF_EXTENDED != 0 {
                PAD_ENTER
            } else {
                e.vkCode as Key
            };
            if dispatch(k, e.flags & LLKHF_UP == 0, e.time, None) {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), n, w, l) }
}

unsafe extern "system" fn pointer(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n == HC_ACTION as i32 && w as u32 != WM_MOUSEMOVE {
        let e = unsafe { &*(l as *const MSLLHOOKSTRUCT) };
        if e.flags & LLMHF_INJECTED == 0 {
            let k = match w as u32 {
                WM_LBUTTONDOWN | WM_LBUTTONUP => 1,
                WM_RBUTTONDOWN | WM_RBUTTONUP => 2,
                WM_MBUTTONDOWN | WM_MBUTTONUP => 4,
                WM_XBUTTONDOWN | WM_XBUTTONUP => 4 + (e.mouseData >> 16) as u8,
                _ => 0,
            };
            if k != 0
                && dispatch(
                    k,
                    matches!(
                        w as u32,
                        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
                    ),
                    e.time,
                    Some(e.pt),
                )
            {
                return 1;
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), n, w, l) }
}

#[derive(Default)]
pub struct Hooks {
    pub devices: Option<crate::hid::Handles>,
    pub raw_buttons: bool,
    #[cfg(test)]
    pub simulated_failures: u8,
    registered: [Option<Hotkey>; 2],
    keyboard: HHOOK,
    mouse: HHOOK,
}
impl Hooks {
    pub fn rebuild(&mut self) {
        self.unregister();
        self.clear_hooks();
        ROUTER.with_borrow_mut(|r| *r = Router::default());
    }
    fn unregister(&mut self) {
        crate::diagnostics::update(|r| r.hotkey_errors = [0; 2]);
        for (i, slot) in self.registered.iter_mut().enumerate() {
            if slot.take().is_some() {
                unsafe {
                    UnregisterHotKey(null_mut(), i as i32 + 1);
                }
            }
        }
    }
    pub fn hotkey(&self, msg: &MSG, window: usize) -> Option<Signal> {
        if !msg.hwnd.is_null() {
            return None;
        }
        let i = msg.wParam.checked_sub(1)?;
        let key = self.registered.get(i)?.as_ref()?.key;
        if (msg.lParam >> 16) as Key != key {
            return None;
        }
        let fg = unsafe { GetForegroundWindow() } as usize;
        Some(Signal::Enable(i == 0, fg != 0 && fg != window))
    }
    // With Raw Input, reserve keyboard controls through Windows as the
    // low-level hook cannot suppress them by device. Never reserve F12.
    fn register_controls(&mut self, keys: [Hotkey; 2]) {
        // A conflict on the stop key must not unregister the start key.
        if self.registered == keys.map(Some) {
            return;
        }
        self.unregister();
        for (i, h) in keys.into_iter().enumerate() {
            let keyboard = !mouse(h.key) && h.key != PAD_ENTER;
            if h.key != F12
                && (self.devices.is_some() && keyboard
                    || h.mods == 0 && (112..=135).contains(&h.key))
            {
                let modifiers = (h.mods & 3) << 1 | (h.mods & 4) >> 2 | (h.mods & 8);
                if unsafe {
                    RegisterHotKey(
                        null_mut(),
                        i as i32 + 1,
                        MOD_NOREPEAT | u32::from(modifiers),
                        h.key.into(),
                    )
                } != 0
                {
                    self.registered[i] = Some(h);
                } else {
                    let code = unsafe { GetLastError() };
                    crate::diagnostics::update(|r| r.hotkey_errors[i] = code.max(1));
                }
            }
        }
    }

    pub fn configure(
        &mut self,
        window: usize,
        s: &Settings,
        enabled: bool,
        listen: bool,
        capture: Option<Capture>,
    ) -> bool {
        // Keep the physical keyboard route installed across enable/disable.
        #[cfg(test)]
        if window == 0 {
            let success = self.simulated_failures == 0;
            self.simulated_failures = self.simulated_failures.saturating_sub(1);
            return success;
        }
        // A global hotkey carries no device ID. Avoid reserving a key that
        // can return through the virtual keyboard, even with other modifiers.
        let p = &s.profiles[s.selected];
        let may_emit_control = enabled
            && p.rows
                .iter()
                .filter(|r| r.enabled)
                .any(|r| match &r.action {
                    Action::Tap(k) => {
                        self.devices.is_some() && s.controls.iter().any(|c| c.key == *k)
                    }
                    Action::Macro(events) => events
                        .iter()
                        .any(|event| s.controls.iter().any(|c| c.key == event.key)),
                });
        if listen && capture.is_none() && !may_emit_control {
            self.register_controls(s.controls);
        } else {
            self.unregister();
        }
        let bindings: [Option<Hotkey>; MAX_ROWS] = std::array::from_fn(|i| {
            if listen && capture.is_none() {
                p.rows.get(i).filter(|r| r.enabled).and_then(Row::hotkey)
            } else {
                None
            }
        });
        let controls = (listen && capture.is_none()).then_some(s.controls);
        // Observe macro output keys too, including keys without a trigger binding.
        let mut outputs = [false; 256];
        if listen && capture.is_none() {
            for row in p.rows.iter().filter(|r| r.enabled) {
                if let Action::Macro(events) = &row.action {
                    for e in events.iter() {
                        outputs[e.key as usize] = true;
                    }
                }
            }
        }
        let keys = listen || capture.is_some();
        let pointer_needed = capture.is_some()
            || controls.is_some_and(|keys| keys.iter().any(|h| mouse(h.key)))
            || enabled && bindings.iter().flatten().any(|h| mouse(h.key))
            || [1, 2, 4, 5, 6].into_iter().any(|k| outputs[k]);
        if !keys || !pointer_needed {
            ROUTER.with_borrow_mut(|r| {
                if !keys {
                    *r = Router::default()
                }
                if !pointer_needed {
                    for i in [1, 2, 4, 5, 6] {
                        r.physical[i] = false;
                        r.suppressed[i] = false;
                        r.triggered[i] = false;
                    }
                }
            });
        }
        ROUTER.with_borrow_mut(|r| {
            r.window = window;
            if r.capture != capture || r.armed != enabled || r.hid != self.devices.is_some() {
                r.suspect_up.fill(false);
                r.missed = 0;
            }
            r.hid = self.devices.is_some();
            r.controls = controls;
            r.armed = enabled;
            r.watched = outputs;
            for k in [91, 92, 160, 161, 162, 163, 164, 165, F12] {
                r.watched[k as usize] = true;
            }
            for h in bindings.iter().flatten().chain(controls.iter().flatten()) {
                r.watched[h.key as usize] = true;
            }
            r.bindings = bindings;
            // A held trigger must be released before a fresh capture can use it.
            if capture.is_some() {
                r.triggered.fill(false);
            }
            r.capture = capture;
        });
        let use_hooks = self.devices.is_none() || capture.is_some();
        self.raw_buttons = pointer_needed && !use_hooks;
        let keys = keys && use_hooks;
        let pointer_needed = pointer_needed && use_hooks;
        unsafe {
            let module = GetModuleHandleW(null_mut());
            for (slot, needed, id, proc) in [
                (
                    &mut self.keyboard,
                    keys,
                    WH_KEYBOARD_LL,
                    Some(keyboard as unsafe extern "system" fn(_, _, _) -> _),
                ),
                (&mut self.mouse, pointer_needed, WH_MOUSE_LL, Some(pointer)),
            ] {
                if needed && slot.is_null() {
                    *slot = SetWindowsHookExW(id, proc, module, 0)
                }
                if !needed && !slot.is_null() {
                    UnhookWindowsHookEx(*slot);
                    *slot = null_mut();
                }
            }
        }
        if keys && self.keyboard.is_null() || pointer_needed && self.mouse.is_null() {
            crate::diagnostics::update(|r| {
                r.stop = if keys && self.keyboard.is_null() {
                    "键盘监听安装失败"
                } else {
                    "鼠标监听安装失败"
                }
            });
            self.unregister();
            self.clear_hooks();
            return false;
        }
        true
    }
    pub fn clear_hooks(&mut self) {
        for h in [&mut self.keyboard, &mut self.mouse] {
            if !h.is_null() {
                unsafe { UnhookWindowsHookEx(*h) };
                *h = null_mut();
            }
        }
    }
}
impl Drop for Hooks {
    fn drop(&mut self) {
        self.unregister();
        self.clear_hooks()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn driver_input_keeps_hold_and_repress_without_hook_recovery() {
        let mut r = Router {
            hid: true,
            armed: true,
            window: 1,
            controls: Some(Settings::default().controls),
            ..Default::default()
        };
        r.watched[49] = true;
        r.bindings[0] = Some(Hotkey { key: 49, mods: 0 });
        for time in 10..15 {
            r.raw_key(49, true, time, || 2);
            r.raw_key(49, true, time, || 2);
            r.raw_key(49, false, time, || 2);
            assert!(matches!(r.pending.pop_front(), Some(Signal::Trigger(0, 2))));
            assert!(matches!(
                r.pending.pop_front(),
                Some(Signal::Release(49, 0))
            ));
            assert!(r.pending.is_empty());
        }
        assert_eq!(r.missed, 0);
    }

    #[test]
    fn raw_mouse_uses_button_edges_and_never_duplicates_recording() {
        let mut r = Router {
            hid: true,
            armed: true,
            window: 1,
            controls: Some(Settings::default().controls),
            ..Default::default()
        };
        for (i, key) in [1, 2, 4, 5, 6].into_iter().enumerate() {
            r.watched[key as usize] = true;
            r.bindings[i] = Some(Hotkey { key, mods: 0 });
            r.raw_buttons(3 << (2 * i), 1, 2, true);
            assert!(matches!(r.pending.pop_front(), Some(Signal::Trigger(j, 2)) if i == j));
            assert!(matches!(r.pending.pop_front(), Some(Signal::Release(k, 0)) if key == k));
        }
        r.raw_buttons(3, 2, 2, false);
        r.capture = Some(Capture::Record);
        r.raw_buttons(3, 3, 1, true);
        assert!(r.pending.is_empty());
    }

    #[test]
    fn mouse_binding_does_not_capture_clicks_outside_target() {
        let mut r = Router {
            window: 1,
            armed: true,
            ..Default::default()
        };
        r.bindings[0] = Some(Hotkey { key: 1, mods: 0 });
        assert!(!r.route(1, true, 0, 2, false));
        assert!(!r.route(1, false, 0, 2, false));
        assert!(r.pending.is_empty());
    }
    #[test]
    fn background_control_and_following_press_are_queued_in_order() {
        let mut r = Router {
            window: 1,
            controls: Some(Settings::default().controls),
            ..Default::default()
        };
        r.bindings[0] = Some(Hotkey { key: 65, mods: 0 });
        assert!(r.route(114, true, 0, 2, true));
        assert!(!r.route(65, true, 1, 2, true));
        assert!(r.route(115, true, 2, 2, true));
        assert!(!r.route(65, false, 3, 2, true));
        assert!(!r.route(65, true, 4, 2, true));
        assert!(matches!(
            r.pending.pop_front(),
            Some(Signal::Enable(true, true))
        ));
        assert!(matches!(r.pending.pop_front(), Some(Signal::Trigger(0, 2))));
        assert!(matches!(
            r.pending.pop_front(),
            Some(Signal::Enable(false, true))
        ));
    }
    #[test]
    fn add_accepts_unwatched_digits_once_from_either_keyboard_path() {
        for k in (49..=53).chain(97..=101) {
            for hook_first in [true, false] {
                let mut r = Router {
                    window: 1,
                    capture: Some(Capture::Add),
                    ..Default::default()
                };
                r.raw_key(k, true, 1, || 2);
                assert!(r.pending.is_empty());
                if hook_first {
                    r.route(k, true, 2, 1, true);
                }
                r.raw_key(k, true, 2, || 1);
                assert!(
                    matches!(r.pending.pop_front(), Some(Signal::Captured(Capture::Add, h)) if h.key == k && h.mods == 0)
                );
                assert!(r.pending.is_empty());
            }
        }
    }
    #[test]
    fn repeated_release_checks_ignore_transient_up_and_clear_stuck_hold() {
        let mut r = Router {
            window: 1,
            armed: true,
            ..Default::default()
        };
        r.bindings[0] = Some(Hotkey { key: 49, mods: 0 });
        r.route(49, true, 1, 2, true);
        for up in [true, false, true] {
            assert!(r.check_release(49, up).is_none());
        }
        assert!(matches!(
            r.check_release(49, true),
            Some(Signal::Release(49, 0))
        ));
        assert!(!r.physical[49] && !r.triggered[49]);
        assert!(r.check_release(49, true).is_none());
    }
    #[test]
    fn registration_conflict_keeps_other_control_and_clears_on_retry() {
        let keys = [Hotkey { key: 134, mods: 0 }, Hotkey { key: 135, mods: 0 }];
        let mut h = Hooks::default();
        unsafe {
            PeekMessageW(&mut MSG::default(), null_mut(), 0, 0, PM_NOREMOVE);
            assert_ne!(RegisterHotKey(null_mut(), 33, MOD_NOREPEAT, 134), 0);
            h.register_controls(keys);
            UnregisterHotKey(null_mut(), 33);
        }
        assert_eq!(h.registered, [None, Some(keys[1])]);
        let report = crate::diagnostics::snapshot();
        assert!(report.build > 0);
        assert!(report.fault().unwrap().contains("占用"));
        h.register_controls(keys);
        assert_eq!(h.registered, keys.map(Some));
        assert!(crate::diagnostics::snapshot().fault().is_none());
    }
    #[test]
    fn raw_recovery_requires_three_distinct_missed_presses() {
        let mut r = Router {
            controls: Some(Settings::default().controls),
            ..Default::default()
        };
        r.watched[49] = true;
        for time in [1, 11] {
            r.raw_key(49, true, time, || 2);
            r.raw_key(49, true, time + 1, || unreachable!());
            r.raw_key(49, false, time + 2, || 2);
        }
        assert!(r.pending.is_empty());
        r.raw_key(49, true, 21, || 2);
        assert!(matches!(r.pending.pop_front(), Some(Signal::Recover)));
        assert_eq!(r.missed, 0);
    }
    #[test]
    fn hotkey_and_raw_input_cannot_restart_after_stop() {
        let mut r = Router::default();
        r.control(u32::MAX, true, true);
        r.control(u32::MAX, true, true);
        r.control(1, false, true);
        r.control(0, true, true);
        r.control(1, true, true);
        assert!(!r.armed);
        assert_eq!(r.pending.len(), 2);
        r.control(2, true, true);
        assert!(r.armed);
    }
    #[test]
    fn delayed_raw_press_cannot_restart_after_hook_release() {
        let mut r = Router {
            controls: Some(Settings::default().controls),
            ..Default::default()
        };
        r.watched[114] = true;
        r.last_hook[114] = Some(2);
        r.raw_key(114, true, u32::MAX, || unreachable!());
        assert!(r.pending.is_empty());
        r.raw_key(114, true, 3, || 2);
        assert!(r.armed);
        r.watched[114] = false;
        r.raw_key(114, false, 4, || 2);
        assert!(!r.physical[114]);
    }
    #[test]
    fn raw_registration_can_be_recreated() {
        for _ in 0..3 {
            let mut raw = RawDevices::new().expect("keyboard registration");
            assert!(raw.watch_buttons(true));
            assert!(raw.watch_buttons(false));
        }
    }
    #[test]
    fn rapid_repress_passes_through_and_ignores_old_raw_release() {
        let mut r = Router {
            window: 1,
            armed: true,
            controls: Some(Settings::default().controls),
            ..Default::default()
        };
        r.watched[49] = true;
        r.bindings[0] = Some(Hotkey { key: 49, mods: 0 });
        for (down, t) in [(true, 9), (false, 10), (true, 10)] {
            r.last_hook[49] = Some(t);
            if !down {
                r.last_hook_up[49] = Some(t);
            }
            assert!(!r.route(49, down, t, 2, true));
        }
        r.raw_key(49, false, 10, || unreachable!());
        r.raw_key(49, true, 10, || unreachable!());
        assert!(r.physical[49]);
        assert_eq!(r.pending.len(), 3);
        r.raw_key(49, false, 11, || 2);
        assert!(!r.physical[49]);
        assert_eq!(r.pending.len(), 4);
    }
    #[test]
    fn raw_and_hook_transitions_share_one_press() {
        let mut r = Router {
            controls: Some(Settings::default().controls),
            window: 1,
            ..Default::default()
        };
        r.watched[114] = true;
        r.watched[65] = true;
        r.bindings[0] = Some(Hotkey { key: 65, mods: 0 });
        r.raw_key(114, true, 1, || 2);
        r.route(114, true, 1, 2, true);
        r.route(65, true, 2, 2, true);
        r.raw_key(65, true, 2, || unreachable!());
        r.raw_key(65, false, 3, || 2);
        assert!(matches!(
            r.pending.pop_front(),
            Some(Signal::Enable(true, true))
        ));
        assert!(matches!(r.pending.pop_front(), Some(Signal::Trigger(0, 2))));
        assert!(matches!(
            r.pending.pop_front(),
            Some(Signal::Release(65, 0))
        ));
        assert!(r.pending.is_empty());
        r.capture = Some(Capture::Record);
        r.raw_key(65, true, 4, || unreachable!());
        assert!(r.pending.is_empty());
    }
    #[test]
    fn own_window_never_receives_generated_repeats() {
        let mut r = Router {
            window: 1,
            armed: true,
            ..Default::default()
        };
        r.bindings[0] = Some(Hotkey { key: 65, mods: 0 });
        assert!(!r.route(65, true, 0, 1, true));
        assert!(r.pending.is_empty());
    }
    #[test]
    fn keyboard_and_mouse_chord() {
        let mut r = Router {
            window: 1,
            capture: Some(Capture::Trigger),
            ..Default::default()
        };
        assert!(r.route(162, true, 0, 1, true));
        assert!(r.route(6, true, 1, 1, true));
        assert!(matches!(
            r.pending.pop_front(),
            Some(Signal::Captured(
                Capture::Trigger,
                Hotkey { key: 6, mods: 1 }
            ))
        ));
    }
    #[test]
    fn physical_digit_passes_through_while_hold_release_is_tracked() {
        let mut r = Router {
            window: 1,
            armed: true,
            ..Default::default()
        };
        r.bindings[0] = Some(Hotkey { key: 49, mods: 0 });
        for down in [true, true, false] {
            assert!(!r.route(49, down, 1, 2, true));
        }
        assert!(matches!(r.pending.pop_front(), Some(Signal::Trigger(0, 2))));
        assert!(matches!(
            r.pending.pop_front(),
            Some(Signal::Release(49, 0))
        ));
        assert!(r.pending.is_empty());
    }
    #[test]
    fn trigger_repeat_and_release() {
        let mut r = Router {
            window: 1,
            armed: true,
            ..Default::default()
        };
        r.bindings[0] = Some(Hotkey { key: 5, mods: 1 });
        assert!(!r.route(162, true, 0, 2, false));
        assert!(!r.route(5, true, 0, 2, true));
        assert!(!r.route(5, true, 0, 2, true));
        assert!(!r.route(5, false, 0, 1, false));
        assert!(matches!(r.pending.pop_front(), Some(Signal::Trigger(0, 2))));
        assert!(matches!(r.pending.pop_front(), Some(Signal::Release(5, 1))));
        assert!(r.pending.is_empty());
    }
    #[test]
    fn capture_never_records_other_windows() {
        let mut r = Router {
            window: 1,
            capture: Some(Capture::Record),
            ..Default::default()
        };
        assert!(!r.route(65, true, 1, 2, true));
        assert!(matches!(r.pending.pop_front(), Some(Signal::Cancel)));
        assert_eq!(r.pending.len(), 0);
    }
}

#[cfg(test)]
mod recording_tests {
    use super::*;
    #[test]
    fn f12_is_an_ordinary_recorded_key() {
        let mut r = Router {
            window: 1,
            capture: Some(Capture::Record),
            ..Default::default()
        };
        assert!(r.route(F12, true, 50, 1, true));
        assert!(matches!(
            r.pending.pop_front(),
            Some(Signal::Record(F12, true, 50))
        ));
        assert!(r.route(F12, false, 100, 1, true));
        assert!(matches!(
            r.pending.pop_back(),
            Some(Signal::Record(F12, false, 100))
        ));
    }
    #[test]
    fn controls_are_global_but_not_recorded_as_commands() {
        let mut r = Router {
            window: 1,
            controls: Some(Settings::default().controls),
            ..Default::default()
        };
        for (k, on) in [(114, true), (115, false)] {
            assert!(r.route(k, true, 0, 1, true));
            assert!(r.route(k, true, 1, 1, true));
            assert!(r.route(k, false, 2, 1, true));
            assert!(matches!(r.pending.pop_front(),Some(Signal::Enable(v,false)) if v==on));
            assert!(matches!(r.pending.pop_front(), Some(Signal::Release(_, 0))));
            assert!(r.pending.is_empty());
        }
        r.capture = Some(Capture::Record);
        assert!(r.route(114, true, 3, 1, true));
        assert!(matches!(
            r.pending.pop_front(),
            Some(Signal::Record(114, true, 3))
        ));
    }
    #[test]
    fn registered_keys_ignore_stale_or_unknown_messages() {
        let mut h = Hooks {
            registered: Settings::default().controls.map(Some),
            ..Default::default()
        };
        let mut m = MSG {
            wParam: 1,
            lParam: 114 << 16,
            ..Default::default()
        };
        assert!(matches!(h.hotkey(&m, 1), Some(Signal::Enable(true, _))));
        m.wParam = 0;
        assert!(h.hotkey(&m, 1).is_none());
        m.wParam = 2;
        assert!(h.hotkey(&m, 1).is_none());
        m.lParam = 115 << 16;
        assert!(matches!(h.hotkey(&m, 1), Some(Signal::Enable(false, _))));
        h.registered[1] = None;
        assert!(h.hotkey(&m, 1).is_none());
        m.wParam = 1;
        m.lParam = 114 << 16;
        assert!(matches!(h.hotkey(&m, 1), Some(Signal::Enable(true, _))));
        h.registered = [None; 2];
        assert!(h.hotkey(&m, 1).is_none());
    }
    #[test]
    fn no_reserved_function_keys() {
        let mut r = Router {
            window: 1,
            armed: true,
            ..Default::default()
        };
        for k in [113, 117, 118, 119, 120, 121, 123] {
            assert!(!r.route(k, true, 0, 2, true));
            assert!(!r.route(k, false, 0, 2, true));
        }
        assert!(r.pending.is_empty());
    }
}
