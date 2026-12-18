use crate::{
    hooks::{self, Capture, Hooks, Signal},
    input::input,
    model::*,
};
use std::{
    ptr::{null, null_mut},
    rc::Rc,
    sync::Arc,
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::Threading::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub const CHANGED: u32 = WM_APP + 1;
pub enum Command {
    Apply(Arc<Settings>, bool, bool),
    Capture(Capture, Recorder),
    Finish,
    Quit,
}
pub enum Notice {
    RawKeyboard(bool),
    Disarmed,
    Enable(bool, bool),
    Progress(Event),
    Running(u64),
    Submitted,
    Idle(Option<&'static str>),
    Captured(Capture, Hotkey),
    Recorded(Vec<Event>),
    Failed,
}

pub struct Worker {
    id: u32,
    tx: Sender<Command>,
    pub rx: Receiver<Notice>,
    handle: Option<thread::JoinHandle<()>>,
}

impl Worker {
    pub fn new(window: usize) -> Self {
        let (tx, commands) = mpsc::channel();
        let (notices, rx) = mpsc::channel();
        let (ready, id) = mpsc::sync_channel(1);
        let handle = thread::spawn(move || unsafe {
            let mut msg = MSG::default();
            PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
            let _ = ready.send(GetCurrentThreadId());
            let mut engine = Engine::new(window, notices);
            let raw = hooks::RawKeyboard::new();
            engine.notify(Notice::RawKeyboard(raw.is_some()));
            let mut timer = Timer::new();
            loop {
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_QUIT {
                        return;
                    }
                    if msg.message == WM_HOTKEY {
                        if let Some(Signal::Enable(on, background)) =
                            engine.hooks.hotkey(&msg, engine.window)
                        {
                            hooks::queue_hotkey(msg.time, on, background)
                        }
                    } else {
                        if msg.message == WM_INPUT
                            && let Some(keyboard) = &raw
                        {
                            keyboard.read(&msg);
                        }
                        DispatchMessageW(&msg);
                    }
                }
                while let Some(signal) = hooks::next() {
                    engine.signal(signal)
                }
                while let Ok(cmd) = commands.try_recv() {
                    if matches!(cmd, Command::Quit) {
                        return;
                    }
                    engine.apply(cmd);
                }
                engine.tick();
                let due = engine.deadline();
                timer.wait(due);
            }
        });
        Self {
            id: id.recv().unwrap(),
            tx,
            rx,
            handle: Some(handle),
        }
    }
    pub fn send(&self, cmd: Command) {
        if self.tx.send(cmd).is_ok() {
            unsafe {
                PostThreadMessageW(self.id, WM_APP, 0, 0);
            }
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.send(Command::Quit);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

struct Timer(HANDLE, Option<Instant>);
impl Timer {
    fn new() -> Self {
        unsafe {
            let mut h = CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            );
            if h.is_null() {
                h = CreateWaitableTimerExW(null(), null(), 0, TIMER_ALL_ACCESS)
            }
            Self(h, None)
        }
    }
    fn wait(&mut self, due: Option<Instant>) {
        let (mut count, mut timeout) = (0, INFINITE);
        if let Some(due) = due {
            let d = due.saturating_duration_since(Instant::now());
            if d.is_zero() {
                return;
            }
            let ticks = -(d.as_nanos().div_ceil(100) as i64);
            if self.1 == Some(due)
                || !self.0.is_null()
                    && unsafe { SetWaitableTimer(self.0, &ticks, 0, None, null(), 0) } != 0
            {
                self.1 = Some(due);
                count = 1;
            } else {
                timeout = d.as_millis() as u32 + 1
            }
        } else if self.1.take().is_some() {
            unsafe {
                CancelWaitableTimer(self.0);
            }
        }
        // No timeout and no active periodic timer while idle.
        unsafe {
            if MsgWaitForMultipleObjectsEx(
                count,
                &self.0,
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            ) == WAIT_OBJECT_0
                && count == 1
            {
                self.1 = None;
            }
        }
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(not(test))]
fn submit(events: &[INPUT]) -> usize {
    unsafe {
        SendInput(
            events.len() as u32,
            events.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        ) as usize
    }
}

// Tests must never send real input, including cleanup on drop.
#[cfg(test)]
use tests::submit;

struct Plan {
    mask: u64,
    native: Vec<INPUT>,
    seq: Sequence,
}
impl Plan {
    fn new(p: &Profile, mask: u64) -> Self {
        let seq = compile(p, mask);
        let native = seq.edges.iter().map(|&(k, d)| input(k, d)).collect();
        Self { mask, native, seq }
    }
}
struct Playback {
    mask: u64,
    target: usize,
    plan: Rc<Plan>,
    cursor: usize,
    due: Instant,
    // Validated sequences never press a virtual key twice without releasing it.
    held: [Key; 256],
    held_len: usize,
    submitted: bool,
}
impl Playback {
    fn new(plan: Rc<Plan>, target: usize) -> Self {
        Self {
            mask: plan.mask,
            target,
            plan,
            cursor: 0,
            due: Instant::now(),
            held: [0; 256],
            held_len: 0,
            submitted: false,
        }
    }
    fn advance(&mut self) -> bool {
        let seq = &self.plan.seq;
        let range = seq.bounds(self.cursor);
        let native = &self.plan.native[range.clone()];
        let n = if native.is_empty() { 0 } else { submit(native) };
        self.submitted |= n > 0;
        for &(k, down) in &seq.edges[range][..n] {
            if down {
                self.held[self.held_len] = k;
                self.held_len += 1;
            } else if let Some(i) = self.held[..self.held_len].iter().rposition(|&h| h == k) {
                self.held.copy_within(i + 1..self.held_len, i);
                self.held_len -= 1;
            }
        }
        let gap = Duration::from_millis(seq.steps[self.cursor].gap.into());
        let now = Instant::now();
        self.due += gap;
        // Avoid emitting a burst after a scheduler stall.
        if self.due <= now {
            self.due = now + gap
        }
        self.cursor = (self.cursor + 1) % seq.steps.len();
        n == native.len()
    }
    fn pointer_outside(&self) -> bool {
        if !self.plan.seq.steps[self.cursor].mouse_down {
            return false;
        }
        let mut pt = POINT::default();
        unsafe {
            GetCursorPos(&mut pt) == 0
                || GetAncestor(WindowFromPoint(pt), GA_ROOT) as usize != self.target
        }
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        for &k in self.held[..self.held_len].iter().rev() {
            submit(&[input(k, false)]);
        }
    }
}

struct Engine {
    window: usize,
    tx: Sender<Notice>,
    hooks: Hooks,
    settings: Arc<Settings>,
    enabled: bool,
    listen: bool,
    play: Option<Playback>,
    cached: Option<Rc<Plan>>,
    capture: Option<Capture>,
    recorder: Recorder,
    expires: Instant,
}
impl Engine {
    fn new(window: usize, tx: Sender<Notice>) -> Self {
        Self {
            window,
            tx,
            hooks: Hooks::default(),
            settings: Arc::default(),
            enabled: false,
            listen: false,
            play: None,
            cached: None,
            capture: None,
            recorder: Recorder::default(),
            expires: Instant::now(),
        }
    }
    fn notify(&self, msg: Notice) {
        let _ = self.tx.send(msg);
        unsafe {
            PostMessageW(self.window as HWND, CHANGED, 0, 0);
        }
    }
    fn configure(&mut self) {
        if !self.hooks.configure(
            self.window,
            &self.settings,
            self.enabled,
            self.listen,
            self.capture,
        ) {
            self.enabled = false;
            self.capture = None;
            self.notify(Notice::Failed);
        }
    }
    fn reset(&mut self) {
        self.cached = None;
        self.play = None;
        self.capture = None;
        self.recorder = Recorder::default();
    }
    fn stop(&mut self, msg: Option<&'static str>) {
        let capturing = self.capture.is_some();
        self.play = None;
        if capturing {
            self.reset()
        }
        self.notify(Notice::Idle(msg));
        if capturing {
            self.configure();
        }
    }
    fn apply(&mut self, cmd: Command) {
        if matches!(cmd, Command::Finish) {
            if self.capture == Some(Capture::Record) {
                let events =
                    std::mem::take(&mut self.recorder).finish(unsafe { GetMessageTime() } as u32);
                self.capture = None;
                self.notify(Notice::Recorded(events));
                self.configure();
            }
            return;
        }
        self.reset();
        match cmd {
            Command::Apply(s, enabled, listen) => {
                self.listen = listen;
                self.settings = s;
                self.enabled = enabled;
            }
            Command::Capture(mode, recorder) => {
                self.recorder = recorder;
                self.capture = Some(mode);
                self.expires = Instant::now()
                    + Duration::from_millis(if mode == Capture::Record {
                        self.recorder.remaining() as u64
                    } else {
                        15000
                    });
            }
            Command::Quit | Command::Finish => return,
        }
        self.configure();
    }
    fn activate(&mut self, mask: u64, target: usize) {
        if mask == 0 {
            self.stop(None);
            return;
        }
        self.play = None;
        let p = &self.settings.profiles[self.settings.selected];
        // Keep one plan for repeated presses; Apply, capture and disable invalidate it.
        if self.cached.as_ref().is_none_or(|plan| plan.mask != mask) {
            self.cached = Some(Rc::new(Plan::new(p, mask)));
        }
        self.play = Some(Playback::new(self.cached.as_ref().unwrap().clone(), target));
        self.notify(Notice::Running(mask));
    }
    fn signal(&mut self, signal: Signal) {
        match signal {
            Signal::Trigger(slot, target) if self.enabled && self.capture.is_none() => {
                let p = &self.settings.profiles[self.settings.selected];
                let Some(row) = p
                    .rows
                    .get(slot)
                    .filter(|r| r.enabled && r.hotkey().is_some())
                else {
                    return;
                };
                let bit = 1u64 << slot;
                let mut mask = self
                    .play
                    .as_ref()
                    .filter(|r| r.target == target)
                    .map_or(0, |r| r.mask);
                if mask & bit != 0 {
                    if !p.hold {
                        self.activate(mask ^ bit, target)
                    }
                    return;
                }
                if matches!(row.action, Action::Macro(_))
                    || p.rows
                        .iter()
                        .enumerate()
                        .any(|(i, r)| mask & (1 << i) != 0 && matches!(r.action, Action::Macro(_)))
                {
                    mask = 0
                }
                self.activate(mask | bit, target);
            }
            Signal::Release(k, mods) => {
                let p = &self.settings.profiles[self.settings.selected];
                if p.hold
                    && let Some(run) = &self.play
                {
                    let mut mask = run.mask;
                    for (i, r) in p.rows.iter().enumerate() {
                        if let Some(h) = r.hotkey()
                            && (h.key == k || h.mods & mods != h.mods)
                        {
                            mask &= !(1u64 << i)
                        }
                    }
                    if mask != run.mask {
                        self.activate(mask, run.target)
                    }
                }
            }
            Signal::Enable(on, background) => {
                if self.listen && self.capture.is_none() {
                    if self.enabled == on {
                        self.notify(Notice::Enable(on, background));
                        return;
                    }
                    self.reset();
                    self.enabled = on;
                    self.notify(Notice::Enable(on, background));
                    self.configure();
                }
            }
            Signal::Emergency => {
                self.reset();
                self.enabled = false;
                self.configure();
                self.notify(Notice::Disarmed);
            }
            Signal::Cancel => self.stop(None),
            Signal::Captured(mode, h) if self.capture == Some(mode) => {
                self.reset();
                self.notify(Notice::Captured(mode, h));
                self.configure();
            }
            Signal::Record(k, d, time) if self.capture == Some(Capture::Record) => {
                let before = self.recorder.events.len();
                if !self.recorder.push(k, d, time) {
                    self.apply(Command::Finish)
                } else if let Some(event) = self.recorder.events.get(before) {
                    self.notify(Notice::Progress(*event))
                }
            }
            _ => {}
        }
    }
    fn deadline(&self) -> Option<Instant> {
        let next = self
            .play
            .as_ref()
            .map(|p| p.due)
            .or_else(|| self.capture.map(|_| self.expires))?;
        let check = Instant::now() + Duration::from_millis(80);
        Some(next.min(check))
    }
    fn tick(&mut self) {
        if let Some(run) = self.play.as_mut() {
            if unsafe { GetForegroundWindow() } as usize != run.target {
                self.stop(None);
            } else if Instant::now() >= run.due {
                let first = !run.submitted;
                if run.pointer_outside() {
                    self.stop(Some("鼠标移出目标窗口，已停止"));
                } else if !run.advance() {
                    self.stop(Some("Windows 未完整接收输入，已停止"));
                } else if first && run.submitted {
                    self.notify(Notice::Submitted);
                }
            }
        } else if self.capture.is_some()
            && (Instant::now() >= self.expires
                || unsafe { GetForegroundWindow() } as usize != self.window)
        {
            if self.capture == Some(Capture::Record) && Instant::now() >= self.expires {
                self.apply(Command::Finish)
            } else {
                self.stop(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    thread_local! {
        static NEXT_LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
        static SENT: RefCell<Vec<INPUT>> = const {RefCell::new(Vec::new())};
    }
    pub(super) fn submit(events: &[INPUT]) -> usize {
        let n = NEXT_LIMIT.replace(usize::MAX).min(events.len());
        SENT.with_borrow_mut(|log| log.extend_from_slice(&events[..n]));
        n
    }

    fn engine(hold: bool) -> Engine {
        SENT.with_borrow_mut(Vec::clear);
        let (tx, _) = mpsc::channel();
        let mut e = Engine::new(0, tx);
        e.enabled = true;
        let p = &mut Arc::make_mut(&mut e.settings).profiles[0];
        p.hold = hold;
        p.rows.push(Row {
            binding: None,
            enabled: true,
            action: Action::Tap(65),
        });
        e
    }
    #[test]
    fn repeated_enable_acknowledges_without_resetting_playback() {
        let mut e = engine(false);
        let (tx, rx) = mpsc::channel();
        e.tx = tx;
        e.listen = true;
        e.signal(Signal::Trigger(0, 1));
        e.signal(Signal::Enable(true, true));
        assert!(matches!(rx.try_recv(), Ok(Notice::Running(1))));
        assert!(matches!(rx.try_recv(), Ok(Notice::Enable(true, true))));
        assert!(e.play.is_some());
    }
    #[test]
    fn timed_press_releases_on_interruption() {
        let mut e = engine(false);
        Arc::make_mut(&mut e.settings).profiles[0].press_ms = 35;
        e.signal(Signal::Trigger(0, 1));
        let run = e.play.as_mut().unwrap();
        assert!(run.advance());
        assert_eq!(run.held_len, 1);
        assert_eq!(run.plan.seq.steps[0].gap, 35);
        assert_eq!(run.plan.seq.steps[1].gap, 5);
        e.signal(Signal::Emergency);
        SENT.with_borrow(|log| unsafe {
            assert_eq!(log.len(), 2);
            assert_ne!(log[1].Anonymous.ki.dwFlags & KEYEVENTF_KEYUP, 0)
        });
    }
    #[test]
    fn switch_ignores_release_and_stops_on_second_press() {
        let mut e = engine(false);
        assert!(e.deadline().is_none());
        e.signal(Signal::Trigger(0, 1));
        e.signal(Signal::Release(65, 0));
        assert!(e.play.is_some());
        e.signal(Signal::Trigger(0, 1));
        assert!(e.deadline().is_none());
    }
    #[test]
    fn independent_keys() {
        for hold in [true, false] {
            let mut e = engine(hold);
            let p = &mut Arc::make_mut(&mut e.settings).profiles[0];
            p.rows.push(Row {
                binding: None,
                enabled: true,
                action: Action::Tap(66),
            });
            e.signal(Signal::Trigger(0, 1));
            assert_eq!(
                e.play.as_ref().unwrap().plan.seq.edges,
                [(65, true), (65, false)]
            );
            e.signal(Signal::Trigger(1, 1));
            assert_eq!(e.play.as_ref().unwrap().mask, 3);
            e.signal(if hold {
                Signal::Release(65, 0)
            } else {
                Signal::Trigger(0, 1)
            });
            assert_eq!(e.play.as_ref().unwrap().mask, 2);
            e.signal(Signal::Emergency);
            assert!(!e.enabled && e.play.is_none());
        }
    }
    #[test]
    fn partial_batch_releases_only_accepted_inputs_in_reverse() {
        let mut e = engine(false);
        let p = &mut Arc::make_mut(&mut e.settings).profiles[0];
        p.simultaneous = true;
        p.rows.push(Row {
            binding: None,
            enabled: true,
            action: Action::Tap(6),
        });
        p.rows.push(Row {
            binding: None,
            enabled: true,
            action: Action::Tap(66),
        });
        e.signal(Signal::Trigger(0, 1));
        e.signal(Signal::Trigger(1, 1));
        e.signal(Signal::Trigger(2, 1));
        NEXT_LIMIT.set(2);
        assert!(!e.play.as_mut().unwrap().advance());
        e.stop(None);
        SENT.with_borrow(|sent| unsafe {
            assert_eq!(sent.len(), 4);
            assert_eq!(sent[1].Anonymous.mi.dwFlags, MOUSEEVENTF_XDOWN);
            assert_eq!(sent[2].Anonymous.mi.dwFlags, MOUSEEVENTF_XUP);
            assert_eq!(sent[2].Anonymous.mi.mouseData, 2);
            assert_eq!(sent[3].Anonymous.ki.wScan, sent[0].Anonymous.ki.wScan);
            assert_ne!(sent[3].Anonymous.ki.dwFlags & KEYEVENTF_KEYUP, 0);
        });
    }
    #[test]
    fn delayed_macro_groups_zero_gap_edges_and_balances_chords() {
        let mut e = engine(false);
        let row = &mut Arc::make_mut(&mut e.settings).profiles[0].rows[0];
        row.binding = Some(Hotkey { key: 120, mods: 0 });
        row.action = Action::Macro(
            [
                Event {
                    key: 65,
                    down: true,
                    ms: 15,
                },
                Event {
                    key: 66,
                    down: true,
                    ms: 0,
                },
                Event {
                    key: 65,
                    down: false,
                    ms: 50,
                },
                Event {
                    key: 66,
                    down: false,
                    ms: 0,
                },
            ]
            .into(),
        );
        e.signal(Signal::Trigger(0, 1));
        let r = e.play.as_mut().unwrap();
        assert!(r.advance());
        assert_eq!(r.held_len, 0);
        assert!(r.advance());
        assert_eq!(r.held_len, 2);
        assert!(r.advance());
        assert_eq!(r.held_len, 0);
        assert_eq!(r.cursor, 0);
        assert_eq!(
            r.plan.seq.steps.iter().map(|s| s.gap).collect::<Vec<_>>(),
            [15, 50, 5]
        );
    }
    #[test]
    fn reuses_only_matching_plans_and_invalidates_on_reset() {
        let mut e = engine(false);
        e.signal(Signal::Trigger(0, 1));
        let first = e.play.as_ref().unwrap().plan.clone();
        e.signal(Signal::Trigger(0, 1));
        e.signal(Signal::Trigger(0, 2));
        assert!(Rc::ptr_eq(&first, &e.play.as_ref().unwrap().plan));
        e.reset();
        assert!(e.cached.is_none());
    }
    #[test]
    fn interrupted_recording_releases_mouse_on_stop_switch_focus_loss_and_exit() {
        for scenario in 0..5 {
            for k in [1, 2, 4, 5, 6] {
                let mut e = engine(false);
                let s = Arc::make_mut(&mut e.settings);
                let other = s.profiles[0].rows[0].clone();
                s.profiles[0].rows.push(other);
                s.profiles[0].rows[0].binding = Some(Hotkey { key: 120, mods: 0 });
                s.profiles[0].rows[0].action = Action::Macro(
                    vec![
                        Event {
                            key: k,
                            down: true,
                            ms: 0,
                        },
                        Event {
                            key: k,
                            down: false,
                            ms: 5000,
                        },
                    ]
                    .into(),
                );
                e.signal(Signal::Trigger(0, usize::MAX));
                assert!(e.play.as_mut().unwrap().advance());
                match scenario {
                    0 => e.signal(Signal::Cancel),
                    1 => e.signal(Signal::Trigger(1, 1)),
                    2 => e.tick(),
                    3 => e.signal(Signal::Emergency),
                    _ => drop(e),
                }
                SENT.with_borrow(|sent| unsafe {
                    assert_eq!(sent.len(), 2);
                    assert_eq!(
                        sent[1].Anonymous.mi.dwFlags,
                        input(k, false).Anonymous.mi.dwFlags
                    );
                    assert_eq!(
                        sent[1].Anonymous.mi.mouseData,
                        input(k, false).Anonymous.mi.mouseData
                    );
                });
            }
        }
    }
    #[test]
    fn rapid_toggle_with_minimum_interval_leaves_no_held_key() {
        let mut e = engine(false);
        Arc::make_mut(&mut e.settings).profiles[0].interval = 1;
        for _ in 0..1000 {
            e.signal(Signal::Trigger(0, 1));
            assert!(e.play.as_mut().unwrap().advance());
            e.signal(Signal::Trigger(0, 1));
            assert!(e.deadline().is_none());
        }
        SENT.with_borrow(|sent| assert_eq!(sent.len(), 2000));
    }
    #[test]
    fn failed_submission_does_not_create_phantom_key_up() {
        let mut e = engine(false);
        e.signal(Signal::Trigger(0, 1));
        NEXT_LIMIT.set(0);
        assert!(!e.play.as_mut().unwrap().advance());
        drop(e);
        SENT.with_borrow(|sent| assert!(sent.is_empty()));
    }
}
