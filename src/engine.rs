use crate::{
    hooks::{self, Capture, Hooks, Signal},
    input::input,
    model::*,
};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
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
    Apply(Box<Settings>, bool),
    Capture(Capture),
    Stop,
    Quit,
}
pub enum Notice {
    Disarmed,
    Order,
    Running(usize),
    Idle(&'static str),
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
            let timer = Timer::new();
            loop {
                while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_QUIT {
                        return;
                    }
                    DispatchMessageW(&msg);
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

struct Timer(HANDLE);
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
            Self(h)
        }
    }
    fn wait(&self, due: Option<Instant>) {
        let (mut count, mut timeout) = (0, INFINITE);
        if let Some(due) = due {
            let d = due.saturating_duration_since(Instant::now());
            if d.is_zero() {
                return;
            }
            let ticks = -(d.as_nanos().div_ceil(100) as i64);
            if !self.0.is_null()
                && unsafe { SetWaitableTimer(self.0, &ticks, 0, None, null(), 0) } != 0
            {
                count = 1;
            } else {
                timeout = d.as_millis() as u32 + 1
            }
        }
        // No timeout and no active periodic timer while idle.
        unsafe {
            MsgWaitForMultipleObjectsEx(count, &self.0, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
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

struct Step {
    native: Vec<INPUT>,
    batch: Batch,
    mouse_down: bool,
}
struct Playback {
    slot: usize,
    target: usize,
    steps: Vec<Step>,
    cursor: usize,
    due: Instant,
    held: Vec<Key>,
}
impl Playback {
    fn new(slot: usize, target: usize, p: &Profile) -> Self {
        let steps = compile(p)
            .into_iter()
            .map(|batch| {
                let native = batch.edges.iter().map(|&(k, d)| input(k, d)).collect();
                let mouse_down = batch.edges.iter().any(|&(k, d)| d && mouse(k));
                Step {
                    native,
                    batch,
                    mouse_down,
                }
            })
            .collect();
        Self {
            slot,
            target,
            steps,
            cursor: 0,
            due: Instant::now(),
            held: Vec::with_capacity(16),
        }
    }
    fn advance(&mut self) -> bool {
        let step = &self.steps[self.cursor];
        let n = unsafe {
            SendInput(
                step.native.len() as u32,
                step.native.as_ptr(),
                size_of::<INPUT>() as i32,
            )
        } as usize;
        for &(k, down) in &step.batch.edges[..n] {
            if down {
                self.held.push(k)
            } else {
                self.held.retain(|key| *key != k)
            }
        }
        let gap = Duration::from_millis(step.batch.gap as u64);
        let now = Instant::now();
        self.due += gap;
        // Avoid emitting a burst after a scheduler stall.
        if self.due <= now {
            self.due = now + gap
        }
        self.cursor = (self.cursor + 1) % self.steps.len();
        n == step.native.len()
    }
    fn pointer_outside(&self) -> bool {
        if !self.steps[self.cursor].mouse_down {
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
        for k in self.held.drain(..).rev() {
            let up = input(k, false);
            unsafe {
                SendInput(1, &up, size_of::<INPUT>() as i32);
            }
        }
    }
}

struct Engine {
    window: usize,
    tx: Sender<Notice>,
    hooks: Hooks,
    settings: Box<Settings>,
    enabled: bool,
    play: Option<Playback>,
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
            settings: Box::default(),
            enabled: false,
            play: None,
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
        if !self
            .hooks
            .configure(self.window, &self.settings, self.enabled, self.capture)
        {
            self.enabled = false;
            self.capture = None;
            self.notify(Notice::Failed);
        }
    }
    fn reset(&mut self) {
        self.play = None;
        self.capture = None;
        self.recorder = Recorder::default();
    }
    fn stop(&mut self, msg: &'static str) {
        let capturing = self.capture.is_some();
        self.reset();
        self.notify(Notice::Idle(msg));
        if capturing {
            self.configure();
        }
    }
    fn apply(&mut self, cmd: Command) {
        self.reset();
        match cmd {
            Command::Apply(s, enabled) => {
                self.settings = s;
                self.enabled = enabled;
            }
            Command::Capture(mode) => {
                self.capture = Some(mode);
                self.expires = Instant::now()
                    + Duration::from_secs(if mode == Capture::Record { 60 } else { 15 });
            }
            Command::Stop => {
                self.notify(Notice::Idle("已停止"));
            }
            Command::Quit => return,
        }
        self.configure();
    }
    fn signal(&mut self, signal: Signal) {
        match signal {
            Signal::Trigger(slot, target) if self.enabled && self.capture.is_none() => {
                let p = &self.settings.profiles[slot];
                if !p.ready() {
                    return;
                }
                if self.play.as_ref().is_some_and(|r| r.slot == slot) {
                    if !p.hold {
                        self.stop("已暂停")
                    }
                } else {
                    self.play = None;
                    self.play = Some(Playback::new(slot, target, p));
                    self.notify(Notice::Running(slot));
                }
            }
            Signal::Release(k, mods) => {
                if let Some(r) = &self.play {
                    let p = &self.settings.profiles[r.slot];
                    if p.hold && (p.trigger.key == k || p.trigger.mods & mods != p.trigger.mods) {
                        self.stop("已松开触发键")
                    }
                }
            }
            Signal::Emergency => {
                self.reset();
                self.enabled = false;
                self.configure();
                self.notify(Notice::Disarmed);
            }
            Signal::Stop => self.stop("已停止"),
            Signal::Order => {
                self.play = None;
                self.notify(Notice::Order)
            }
            Signal::Cancel => self.stop("已取消采集"),
            Signal::Captured(mode, h) if self.capture == Some(mode) => {
                self.reset();
                self.notify(Notice::Captured(mode, h));
                self.configure();
            }
            Signal::Record(k, d, time) if self.capture == Some(Capture::Record) => {
                if !self.recorder.push(k, d, time) {
                    self.stop("超过录制上限，录制已取消")
                }
            }
            Signal::Finish(time) if self.capture == Some(Capture::Record) => {
                let events = std::mem::take(&mut self.recorder).finish(time);
                self.capture = None;
                self.notify(Notice::Recorded(events));
                self.configure();
            }
            _ => {}
        }
    }
    fn deadline(&self) -> Option<Instant> {
        let check = Instant::now() + Duration::from_millis(80);
        if self.capture.is_some() {
            return Some(self.expires.min(check));
        }
        self.play.as_ref().map(|p| p.due.min(check))
    }
    fn tick(&mut self) {
        if let Some(run) = self.play.as_mut() {
            if unsafe { GetForegroundWindow() } as usize != run.target {
                self.stop("已切换窗口，自动停止");
            } else if Instant::now() >= run.due {
                if run.pointer_outside() {
                    self.stop("鼠标移出目标窗口，已停止");
                } else if !run.advance() {
                    self.stop("输入发送失败，已停止。请检查目标程序权限");
                }
            }
        } else if self.capture.is_some()
            && (Instant::now() >= self.expires
                || unsafe { GetForegroundWindow() } as usize != self.window)
        {
            self.stop("窗口切换或超时，已取消采集");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Exercise the state machine without ticking, sending input, or installing hooks.
    fn engine(hold: bool) -> Engine {
        let (tx, _) = mpsc::channel();
        let mut e = Engine::new(0, tx);
        e.enabled = true;
        let p = &mut e.settings.profiles[0];
        p.hold = hold;
        p.trigger.mods = 1;
        p.rows.push(Row {
            enabled: true,
            action: Action::Tap(65),
        });
        e
    }
    #[test]
    fn switch_ignores_release_and_stops_on_second_press() {
        let mut e = engine(false);
        assert!(e.deadline().is_none());
        e.signal(Signal::Trigger(0, 1));
        e.signal(Signal::Release(117, 0));
        assert!(e.play.is_some());
        e.signal(Signal::Trigger(0, 1));
        assert!(e.deadline().is_none());
    }
    #[test]
    fn hold_stops_on_either_part_of_a_chord() {
        let mut e = engine(true);
        for (key, mods) in [(117, 1), (162, 0)] {
            e.signal(Signal::Trigger(0, 1));
            e.signal(Signal::Release(65, 1));
            assert!(e.play.is_some());
            e.signal(Signal::Release(key, mods));
            assert!(e.play.is_none());
        }
    }
    #[test]
    fn order_and_emergency_stop() {
        let mut e = engine(false);
        e.signal(Signal::Trigger(0, 1));
        e.signal(Signal::Order);
        assert!(e.play.is_none());
        e.signal(Signal::Trigger(0, 1));
        e.signal(Signal::Emergency);
        e.signal(Signal::Trigger(0, 1));
        assert!(!e.enabled && e.play.is_none());
    }
}
