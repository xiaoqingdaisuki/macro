use crate::model::*;
use std::{cell::RefCell, collections::VecDeque, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Capture {
    Add,
    Trigger,
    Pause,
    Order,
    Record,
}

pub enum Signal {
    Trigger(usize, usize),
    Release(Key, u8),
    Emergency,
    Stop,
    Order,
    Cancel,
    Captured(Capture, Hotkey),
    Record(Key, bool, u32),
    Finish(u32),
}

struct Router {
    window: usize,
    bindings: [Option<Hotkey>; 4],
    pause: Option<Hotkey>,
    order: Option<Hotkey>,
    capture: Option<Capture>,
    physical: [bool; 256],
    suppressed: [bool; 256],
    pending: VecDeque<Signal>,
}

impl Default for Router {
    fn default() -> Self {
        Self {
            window: 0,
            bindings: [None; 4],
            pause: None,
            order: None,
            capture: None,
            physical: [false; 256],
            suppressed: [false; 256],
            pending: VecDeque::new(),
        }
    }
}
impl Router {
    fn mods(&self) -> u8 {
        [91, 92, 160, 161, 162, 163, 164, 165]
            .into_iter()
            .filter(|k| self.physical[*k as usize])
            .fold(0, |m, k| m | modifier(k))
    }
    fn route(&mut self, k: Key, down: bool, time: u32, foreground: usize, inside: bool) -> bool {
        let i = k as usize;
        if std::mem::replace(&mut self.physical[i], down) == down {
            return self.suppressed[i];
        }
        let prior = std::mem::take(&mut self.suppressed[i]);
        let mods = self.mods();
        if !down && (prior || modifier(k) != 0) {
            self.pending.push_back(Signal::Release(k, mods))
        }
        if down && k == F12 && mods & 5 == 5 {
            self.capture = None;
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
                Capture::Record if k == ESC && down => Signal::Cancel,
                Capture::Record if k == F12 && down => Signal::Finish(time),
                Capture::Record => {
                    self.pending.push_back(Signal::Record(k, down, time));
                    return true;
                }
                Capture::Add if down => Signal::Captured(mode, Hotkey { key: k, mods: 0 }),
                Capture::Trigger | Capture::Pause | Capture::Order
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
        if !down || foreground == self.window || foreground == 0 || mouse(k) && !inside {
            return prior;
        }
        if self.pause.is_some_and(|h| h.hits(k, mods)) {
            self.pending.push_back(Signal::Stop);
        } else if self.order.is_some_and(|h| h.hits(k, mods)) {
            self.pending.push_back(Signal::Order);
        } else if let Some(slot) = self
            .bindings
            .iter()
            .position(|h| h.is_some_and(|h| h.hits(k, mods)))
        {
            self.pending.push_back(Signal::Trigger(slot, foreground));
        } else {
            return false;
        }
        self.suppressed[i] = true;
        true
    }
}

thread_local! {static ROUTER:RefCell<Router>=RefCell::new(Router::default());}
pub fn next() -> Option<Signal> {
    ROUTER.with_borrow_mut(|r| r.pending.pop_front())
}

fn dispatch(k: Key, down: bool, time: u32, pt: Option<POINT>) -> bool {
    if !valid(k) {
        return false;
    }
    let fg = unsafe { GetForegroundWindow() } as usize;
    let inside =
        pt.is_none_or(|pt| unsafe { GetAncestor(WindowFromPoint(pt), GA_ROOT) } as usize == fg);
    ROUTER.with_borrow_mut(|r| r.route(k, down, time, fg, inside))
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
    keyboard: HHOOK,
    mouse: HHOOK,
}
impl Hooks {
    pub fn configure(
        &mut self,
        window: usize,
        s: &Settings,
        enabled: bool,
        capture: Option<Capture>,
    ) -> bool {
        let active = enabled && s.profiles.iter().any(Profile::ready);
        let keys = active || capture.is_some();
        let pointer_needed = capture.is_some()
            || active
                && (mouse(s.pause.key)
                    || mouse(s.order.key)
                    || s.profiles.iter().any(|p| p.ready() && mouse(p.trigger.key)));
        if !keys || !pointer_needed {
            ROUTER.with_borrow_mut(|r| {
                if !keys {
                    *r = Router::default()
                }
                if !pointer_needed {
                    for i in [1, 2, 4, 5, 6] {
                        r.physical[i] = false;
                        r.suppressed[i] = false
                    }
                }
            });
        }
        ROUTER.with_borrow_mut(|r| {
            r.window = window;
            r.bindings = std::array::from_fn(|i| {
                let p = &s.profiles[i];
                (active && p.ready()).then_some(p.trigger)
            });
            r.pause = active.then_some(s.pause);
            r.order = active.then_some(s.order);
            r.capture = capture;
        });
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
            self.clear();
            return false;
        }
        true
    }
    fn clear(&mut self) {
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
        self.clear()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mouse_binding_does_not_capture_clicks_outside_target() {
        let mut r = Router {
            window: 1,
            ..Default::default()
        };
        r.bindings[0] = Some(Hotkey { key: 1, mods: 0 });
        assert!(!r.route(1, true, 0, 2, false));
        assert!(!r.route(1, false, 0, 2, false));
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
    fn trigger_repeat_and_release() {
        let mut r = Router {
            window: 1,
            ..Default::default()
        };
        r.bindings[0] = Some(Hotkey { key: 5, mods: 1 });
        assert!(!r.route(162, true, 0, 2, false));
        assert!(r.route(5, true, 0, 2, true));
        assert!(r.route(5, true, 0, 2, true));
        assert!(r.route(5, false, 0, 1, false));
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
