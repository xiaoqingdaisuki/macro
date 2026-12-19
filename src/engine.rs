use crate::{
    diagnostics::{self, update},
    hid,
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
    Session(u8, bool),
    Inspect,
    Apply(Arc<Settings>, bool, bool),
    Capture(Capture, Recorder),
    AddKey(Key),
    WindowKey(Capture, Key, bool, u8, u32),
    Finish,
    Quit,
}
pub enum Notice {
    Snapshot(diagnostics::Report),
    RawKeyboard(bool),
    #[cfg(feature = "hid")]
    Backend(hid::Status),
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
    setup: Option<thread::JoinHandle<()>>,
}

impl Worker {
    pub fn finished(&self) -> bool {
        self.handle.as_ref().is_none_or(|h| h.is_finished())
    }
    pub fn new(window: usize, _settings: &Settings) -> Self {
        #[cfg(feature = "hid")]
        let with_mouse = hid::needs_mouse(_settings);
        let (tx, commands) = mpsc::channel();
        let (notices, rx) = mpsc::channel();
        let (ready, id) = mpsc::sync_channel(1);
        #[cfg(feature = "hid")]
        let (opened, driver) = mpsc::channel();
        let handle = thread::spawn(move || {
            let failure = notices.clone();
            let result = std::panic::catch_unwind(move || unsafe {
                let mut msg = MSG::default();
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                let mut engine = Engine::new(window, notices);
                let mut raw = hooks::RawDevices::new().or_else(hooks::RawDevices::new);
                let _ = ready.send((GetCurrentThreadId(), raw.is_some()));
                engine.notify(Notice::RawKeyboard(raw.is_some()));
                #[cfg(feature = "hid")]
                if raw.is_none() {
                    engine.notify(Notice::Backend(hid::Status::System("Raw Input 不可用")));
                }
                let mut timer = Timer::new();
                loop {
                    for _ in 0..128 {
                        if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
                            break;
                        }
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
                            if matches!(msg.message, WM_INPUT | WM_INPUT_DEVICE_CHANGE)
                                && let Some(devices) = &mut raw
                            {
                                devices.read(&msg, engine.hooks.devices);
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
                        if let Command::Session(flag, pause) = cmd {
                            let old = engine.paused;
                            engine.session(flag, pause);
                            if old == 0 && engine.paused != 0 {
                                drop(raw.take());
                            }
                            if old != 0 && engine.paused == 0 {
                                raw = hooks::RawDevices::new().or_else(hooks::RawDevices::new);
                                engine.notify(Notice::RawKeyboard(raw.is_some()));
                                #[cfg(feature = "hid")]
                                if let Some(driver) = &engine.driver
                                    && (raw.is_none() || !driver.borrow().connected())
                                {
                                    engine.driver_lost();
                                }
                            }
                        } else if engine.paused == 0 {
                            engine.apply(cmd);
                        }
                    }
                    // A held toggle may have started during deployment. Switch
                    // at a cycle boundary, never between a press and release.
                    #[cfg(feature = "hid")]
                    if engine.paused == 0
                        && engine
                            .play
                            .as_ref()
                            .is_none_or(|run| run.cursor == 0 && run.held_len == 0)
                        && engine.capture.is_none()
                        && let Ok(result) = driver.try_recv()
                    {
                        engine.connect(result, raw.is_some());
                    }
                    if let Some(devices) = &mut raw
                        && !devices.watch_buttons(engine.hooks.raw_buttons)
                    {
                        engine.driver_lost();
                    }
                    if !engine.release_fault() {
                        engine.tick();
                        engine.release_fault();
                    }
                    #[cfg(feature = "hid")]
                    let process = engine.driver.as_ref().map(|d| d.borrow().process());
                    #[cfg(not(feature = "hid"))]
                    let process = None;
                    if timer.wait(engine.deadline(), process) {
                        engine.driver_lost();
                    }
                }
            });
            if result.is_err() {
                let _ = failure.send(Notice::Failed);
                unsafe {
                    PostMessageW(window as HWND, CHANGED, 0, 0);
                }
            }
        });
        let (id, _registered) = id.recv().unwrap_or_default();
        // Keep driver deployment off both the UI and the input thread.
        #[cfg(not(feature = "hid"))]
        let setup = None;
        #[cfg(feature = "hid")]
        let setup = _registered.then(|| {
            thread::spawn(move || {
                if opened.send(hid::Driver::open(with_mouse)).is_ok() {
                    unsafe { PostThreadMessageW(id, WM_APP, 0, 0) };
                }
            })
        });
        Self {
            id,
            tx,
            rx,
            handle: Some(handle),
            setup,
        }
    }
    pub fn send(&self, cmd: Command) {
        if self.id != 0 && self.tx.send(cmd).is_ok() {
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
        if let Some(h) = self.setup.take() {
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
            let precise = !h.is_null();
            if !precise {
                h = CreateWaitableTimerExW(null(), null(), 0, TIMER_ALL_ACCESS)
            }
            update(|r| {
                r.timer = if precise {
                    "高精度"
                } else if h.is_null() {
                    "超时等待"
                } else {
                    "标准计时"
                }
            });
            Self(h, None)
        }
    }
    // Returning true means the bridge exited, even during a long hold or idle.
    fn wait(&mut self, due: Option<Instant>, process: Option<HANDLE>) -> bool {
        let (mut count, mut timeout) = (0, INFINITE);
        if let Some(due) = due {
            let d = due.saturating_duration_since(Instant::now());
            if d.is_zero() {
                return false;
            }
            let ticks = -(d.as_nanos().div_ceil(100) as i64);
            if self.1 == Some(due)
                || !self.0.is_null()
                    && unsafe { SetWaitableTimer(self.0, &ticks, 0, None, null(), 0) } != 0
            {
                self.1 = Some(due);
                count = 1;
            } else {
                self.1 = None;
                timeout = d.as_millis() as u32 + 1
            }
        } else if self.1.take().is_some() {
            unsafe {
                CancelWaitableTimer(self.0);
            }
        }
        // Wait on the process along with the timer, without idle polling.
        let mut handles = [self.0, null_mut()];
        if let Some(process) = process {
            handles[count as usize] = process;
        }
        let event = unsafe {
            MsgWaitForMultipleObjectsEx(
                count + u32::from(process.is_some()),
                handles.as_ptr(),
                timeout,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            )
        };
        if event == WAIT_OBJECT_0 && count == 1 {
            self.1 = None;
        }
        process.is_some() && event == WAIT_OBJECT_0 + count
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

mod output;

mod playback;
use playback::{Plan, Playback};

struct Engine {
    window: usize,
    tx: Sender<Notice>,
    hooks: Hooks,
    settings: Arc<Settings>,
    enabled: bool,
    listen: bool,
    play: Option<Playback>,
    driver: Option<hid::Shared>,
    cached: Option<Rc<Plan>>,
    capture: Option<Capture>,
    recorder: Recorder,
    expires: Instant,
    paused: u8,
    last_repair: Option<Instant>,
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
            driver: None,
            cached: None,
            capture: None,
            recorder: Recorder::default(),
            expires: Instant::now(),
            paused: 0,
            last_repair: None,
        }
    }
    fn notify(&self, msg: Notice) {
        let _ = self.tx.send(msg);
        unsafe {
            PostMessageW(self.window as HWND, CHANGED, 0, 0);
        }
    }
    #[cfg(feature = "hid")]
    fn connect(&mut self, result: Result<hid::Driver, &'static str>, registered: bool) {
        let status = match result.and_then(|mut driver| {
            if !registered || !driver.connected() {
                return Err("无法隔离虚拟设备输入");
            }
            driver.prepare(&self.settings)?;
            Ok(driver)
        }) {
            Ok(driver) => {
                self.hooks.devices = Some(driver.handles);
                self.driver = Some(Rc::new(std::cell::RefCell::new(driver)));
                if let Some(run) = self.play.as_mut() {
                    run.driver = self.driver.clone();
                }
                self.configure();
                hid::Status::Active
            }
            Err(reason) => hid::Status::System(reason),
        };
        self.notify(Notice::Backend(status));
    }
    #[cfg(not(feature = "hid"))]
    fn driver_lost(&mut self) {
        unreachable!("no driver process")
    }
    #[cfg(feature = "hid")]
    fn driver_lost(&mut self) {
        if self.driver.is_none() {
            return;
        }
        self.reset();
        self.enabled = false;
        self.hooks.rebuild();
        self.hooks.devices = None;
        self.driver = None;
        output::take_fault();
        self.configure();
        self.notify(Notice::Disarmed);
        self.notify(Notice::Backend(hid::Status::System(
            "HIDMaestro 连接已断开",
        )));
        self.notify(Notice::Idle(Some("HID 断开，重新启用后使用系统输入")));
    }
    fn release_fault(&mut self) -> bool {
        #[cfg(feature = "hid")]
        if self.driver.as_ref().is_some_and(|d| d.borrow().failed) {
            self.driver_lost();
            return true;
        }
        if !output::take_fault() {
            return false;
        }
        self.reset();
        self.enabled = false;
        self.configure();
        self.notify(Notice::Disarmed);
        self.notify(Notice::Idle(Some("松键失败，请手动按下并松开相关按键")));
        true
    }
    fn session(&mut self, flag: u8, pause: bool) {
        let old = self.paused;
        if pause {
            self.paused |= flag;
        } else {
            self.paused &= !flag;
        }
        if old == self.paused {
            return;
        }
        if old == 0 {
            self.reset();
            self.enabled = false;
            self.listen = false;
            self.hooks.rebuild();
            update(|r| r.stop = "锁屏或休眠，已停用");
            self.notify(Notice::Disarmed);
        }
        if self.paused == 0 {
            self.listen = true;
            self.install(true);
        }
    }
    fn configure(&mut self) {
        self.install(false);
    }
    fn install(&mut self, recovering: bool) {
        for attempt in 0..3 {
            if self.hooks.configure(
                self.window,
                &self.settings,
                self.enabled,
                self.listen,
                self.capture,
            ) {
                if recovering || attempt > 0 {
                    update(|r| r.recoveries += 1);
                }
                return;
            }
            self.hooks.rebuild();
        }
        self.reset();
        self.enabled = false;
        self.listen = false;
        self.notify(Notice::Failed);
    }
    fn reset(&mut self) {
        self.cached = None;
        self.play = None;
        self.capture = None;
        self.recorder = Recorder::default();
    }
    fn stop(&mut self, msg: Option<&'static str>) {
        if let Some(reason) = msg {
            update(|r| r.stop = reason);
        }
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
        if let Command::WindowKey(mode, key, down, mods, time) = cmd {
            if self.capture != Some(mode) || !valid(key) {
                return;
            }
            if down && key == F12 && mods & 5 == 5 {
                self.signal(Signal::Emergency);
            } else if down && key == ESC && mode != Capture::Add {
                self.signal(Signal::Cancel);
            } else if mode == Capture::Record {
                self.signal(Signal::Record(key, down, time));
            } else if matches!(mode, Capture::Control(_) | Capture::Trigger)
                && down
                && modifier(key) == 0
            {
                self.signal(Signal::Captured(mode, Hotkey { key, mods }));
            }
            return;
        }
        if matches!(cmd, Command::Inspect) {
            self.notify(Notice::Snapshot(diagnostics::snapshot()));
            return;
        }
        if let Command::AddKey(key) = cmd {
            if self.capture == Some(Capture::Add) && valid(key) && !mouse(key) {
                self.signal(Signal::Captured(Capture::Add, Hotkey { key, mods: 0 }));
            }
            return;
        }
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
        if self.play.is_some() {
            update(|r| r.stop = "界面停用或配置变更");
        }
        self.reset();
        match cmd {
            Command::Apply(s, enabled, listen) => {
                self.listen = listen;
                self.settings = s;
                self.enabled = enabled;
                #[cfg(feature = "hid")]
                if let Some(driver) = &self.driver {
                    let result = driver.borrow_mut().prepare(&self.settings);
                    match result {
                        Ok(ids) => self.hooks.devices = Some(ids),
                        Err(_) => return self.driver_lost(),
                    }
                }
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
            Command::Quit
            | Command::Finish
            | Command::AddKey(_)
            | Command::WindowKey(..)
            | Command::Session(..)
            | Command::Inspect => return,
        }
        self.configure();
    }
    fn activate(&mut self, mask: u64, target: usize) {
        if mask == 0 {
            update(|r| r.stop = "执行键停止或松开");
            self.stop(None);
            return;
        }
        let p = &self.settings.profiles[self.settings.selected];
        // Keep one plan for repeated presses; Apply, capture and disable invalidate it.
        let pid = diagnostics::pid(target);
        if self
            .cached
            .as_ref()
            .is_none_or(|plan| plan.mask != mask || plan.pid != pid)
        {
            self.cached = Some(Rc::new(Plan::new(p, mask, pid)));
        }
        update(|r| {
            r.pid = pid;
            r.stop = "";
        });
        let mut next = Playback::new(
            self.cached.as_ref().unwrap().clone(),
            target,
            self.driver.clone(),
        );
        if let Some(mut old) = self.play.take() {
            next.inherit(&mut old);
        }
        self.play = Some(next);
        self.notify(Notice::Running(mask));
    }
    fn signal(&mut self, signal: Signal) {
        match signal {
            Signal::DriverLost => self.driver_lost(),
            Signal::Recover if self.listen && self.capture.is_none() => {
                if self
                    .last_repair
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
                {
                    self.last_repair = Some(Instant::now());
                    self.hooks.clear_hooks();
                    self.install(true);
                }
            }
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
                update(|r| r.triggers += 1);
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
                    if on && background && self.play.is_none() {
                        let pid = diagnostics::pid(unsafe { GetForegroundWindow() } as usize);
                        update(|r| r.pid = pid);
                    } else if !on && self.play.is_some() {
                        update(|r| r.stop = "停止热键");
                    }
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
            Signal::Emergency | Signal::Disconnected => {
                update(|r| {
                    r.stop = if matches!(signal, Signal::Disconnected) {
                        "键鼠设备断开，已停用"
                    } else {
                        "紧急停用"
                    }
                });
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
        if let Some(run) = self.play.as_mut()
            && Instant::now() >= run.check_at
        {
            let profile = &self.settings.profiles[self.settings.selected];
            let mut pending = run.mask;
            let mut lost = None;
            while pending != 0 {
                let i = pending.trailing_zeros() as usize;
                pending &= pending - 1;
                let row = &profile.rows[i];
                if let Some(h) = row.hotkey()
                    && run.can_check(h.key)
                    && let Some(s) = hooks::reconcile(h.key)
                {
                    lost = Some(s);
                    break;
                }
            }
            // Avoid sampling the same phase of a 5 ms cycle every time.
            run.check_at = Instant::now() + Duration::from_millis(101);
            if let Some(s) = lost {
                self.signal(s);
            }
        }
        if let Some(run) = self.play.as_mut() {
            let fg = unsafe { GetForegroundWindow() } as usize;
            if fg != run.target {
                let pid = diagnostics::pid(fg);
                update(|r| r.stop = diagnostics::changed(r.pid, pid));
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
        static REJECT: Cell<bool> = const {Cell::new(false)};
        static NEXT_LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
        static SENT: RefCell<Vec<INPUT>> = const {RefCell::new(Vec::new())};
    }
    pub(super) fn submit(events: &[INPUT]) -> usize {
        if REJECT.get() {
            return 0;
        }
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
    #[cfg(feature = "hid")]
    #[test]
    fn unavailable_driver_keeps_first_launch_usable() {
        let mut e = engine(false);
        let (tx, rx) = mpsc::channel();
        e.tx = tx;
        e.connect(Err("测试失败"), true);
        assert!(matches!(
            rx.recv().unwrap(),
            Notice::Backend(hid::Status::System("测试失败"))
        ));
        assert!(e.driver.is_none() && e.hooks.devices.is_none());
        e.signal(Signal::Trigger(0, 1));
        assert!(e.play.as_mut().unwrap().advance());
        e.stop(None);
        SENT.with_borrow(|s| assert_eq!(s.len(), 2));
    }

    #[test]
    fn recovery_is_rate_limited_and_stops_after_three_failures() {
        update(|r| *r = Default::default());
        let mut e = engine(false);
        e.listen = true;
        e.hooks.simulated_failures = 2;
        e.signal(Signal::Recover);
        e.signal(Signal::Recover);
        assert!(e.enabled && e.listen);
        assert_eq!(diagnostics::snapshot().recoveries, 1);
        e.hooks.simulated_failures = 4;
        e.last_repair = None;
        e.signal(Signal::Recover);
        assert_eq!(e.hooks.simulated_failures, 1);
        assert!(!e.listen && !e.enabled && e.deadline().is_none());
    }
    #[test]
    fn worker_rebuilds_after_nested_pause_and_records_again() {
        let (tx, rx) = mpsc::channel();
        let mut e = Engine::new(0, tx);
        for _ in 0..15 {
            e.session(1, true);
            e.session(2, true);
            e.session(1, false);
            assert!(!e.listen);
            e.session(2, false);
            assert!(e.listen && !e.enabled);
        }
        e.apply(Command::Capture(Capture::Record, Recorder::default()));
        for (k, t) in [(49, 10), (2, 50)] {
            e.apply(Command::WindowKey(Capture::Record, k, true, 0, t));
            e.apply(Command::WindowKey(Capture::Record, k, false, 0, t + 10));
        }
        e.apply(Command::Finish);
        assert!(
            rx.try_iter().any(
                |n| matches!(n,Notice::Recorded(events) if events.len()==4 && events[3].ms==10)
            )
        );
    }
    #[test]
    fn lock_and_sleep_never_resume_a_held_action() {
        let mut e = engine(true);
        e.signal(Signal::Trigger(0, 1));
        assert!(e.play.as_mut().unwrap().advance());
        e.session(1, true);
        e.session(2, true);
        e.session(2, false);
        assert_eq!(e.paused, 1);
        assert!(!e.enabled && !e.listen && e.play.is_none());
        SENT.with_borrow(|s| assert_eq!(s.len(), 2));
    }
    #[test]
    fn retry_only_failed_releases_and_bound_total_failure() {
        update(|r| *r = Default::default());
        let mut e = engine(false);
        NEXT_LIMIT.set(0);
        output::release(None, &mut [65, 66]);
        assert!(!e.release_fault());
        SENT.with_borrow(|s| unsafe {
            assert_eq!(s.len(), 2);
            assert_eq!(s[0].Anonymous.ki.wScan, input(65, false).Anonymous.ki.wScan);
            assert_eq!(s[1].Anonymous.ki.wScan, input(66, false).Anonymous.ki.wScan);
        });
        REJECT.set(true);
        output::release(None, &mut [65]);
        REJECT.set(false);
        assert!(e.release_fault());
        assert!(!e.enabled && !e.release_fault());
        let r = diagnostics::snapshot();
        assert_eq!((r.accepted, r.rejected, r.release_failures), (2, 4, 1));
    }
    #[test]
    fn unwind_releases_pending_input() {
        let mut e = engine(true);
        e.signal(Signal::Trigger(0, 1));
        assert!(e.play.as_mut().unwrap().advance());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _engine = e;
            panic!("simulated worker failure");
        }));
        assert!(result.is_err());
        SENT.with_borrow(|s| assert_eq!(s.len(), 2));
    }
    #[test]
    fn digits_use_scan_codes_for_normal_and_interrupted_releases() {
        for digit in b'0'..=b'9' {
            for interrupted in [true, false] {
                let mut e = engine(false);
                let p = &mut Arc::make_mut(&mut e.settings).profiles[0];
                p.rows[0].action = Action::Tap(digit);
                let mut run = Playback::new(Rc::new(Plan::new(p, 1, 1)), 1, None);
                assert!(run.advance());
                if !interrupted {
                    assert!(run.advance());
                }
                drop(run);
                SENT.with_borrow(|log| unsafe {
                    assert_eq!(log.len(), 2);
                    for (i, event) in log.iter().enumerate() {
                        let key = event.Anonymous.ki;
                        assert_eq!(key.wVk, 0);
                        let scan = MapVirtualKeyW(digit.into(), MAPVK_VK_TO_VSC) as u16;
                        assert_ne!(scan, 0);
                        assert_eq!(key.wScan, scan);
                        assert_ne!(key.dwFlags & KEYEVENTF_SCANCODE, 0);
                        assert_eq!(key.dwFlags & KEYEVENTF_KEYUP != 0, i == 1);
                    }
                });
            }
        }
    }
    #[test]
    fn snapshot_counts_failed_input_without_resetting_playback() {
        update(|r| *r = Default::default());
        let mut e = engine(false);
        let (tx, rx) = mpsc::channel();
        e.tx = tx;
        e.signal(Signal::Trigger(0, 1));
        assert!(e.play.as_mut().unwrap().advance());
        NEXT_LIMIT.set(0);
        assert!(!e.play.as_mut().unwrap().advance());
        e.apply(Command::Inspect);
        assert!(e.play.is_some());
        assert!(matches!(rx.try_recv(), Ok(Notice::Running(_))));
        let Notice::Snapshot(r) = rx.try_recv().unwrap() else {
            panic!()
        };
        assert_eq!((r.triggers, r.accepted, r.rejected), (1, 1, 1));
        e.signal(Signal::Disconnected);
        assert!(!e.enabled && e.play.is_none());
        assert_eq!(diagnostics::snapshot().accepted, 2);
    }
    #[test]
    fn foreground_recording_keeps_edges_gaps_and_ignores_repeats() {
        let mut e = engine(false);
        e.capture = Some(Capture::Record);
        for (k, down, t) in [
            (49, true, 10),
            (49, true, 12),
            (49, false, 30),
            (2, true, 50),
            (2, false, 55),
        ] {
            e.apply(Command::WindowKey(Capture::Record, k, down, 0, t));
        }
        assert_eq!(
            e.recorder
                .events
                .iter()
                .map(|e| (e.key, e.down, e.ms))
                .collect::<Vec<_>>(),
            [(49, true, 0), (49, false, 20), (2, true, 20), (2, false, 5)]
        );
        e.capture = None;
        e.apply(Command::WindowKey(Capture::Record, 50, true, 0, 60));
        assert_eq!(e.recorder.events.len(), 4);
    }
    #[test]
    fn window_key_fallback_only_completes_one_active_add() {
        let (tx, rx) = mpsc::channel();
        let mut e = Engine::new(0, tx);
        e.apply(Command::AddKey(49));
        assert!(rx.try_recv().is_err());
        e.capture = Some(Capture::Add);
        e.apply(Command::AddKey(49));
        e.apply(Command::AddKey(49));
        assert!(matches!(
            rx.try_recv(),
            Ok(Notice::Captured(Capture::Add, Hotkey { key: 49, mods: 0 }))
        ));
        assert!(rx.try_recv().is_err());
        e.capture = Some(Capture::Record);
        e.apply(Command::AddKey(50));
        assert!(e.capture == Some(Capture::Record));
        assert!(rx.try_recv().is_err());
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
        Arc::make_mut(&mut e.settings).profiles[0].interval = 35;
        e.signal(Signal::Trigger(0, 1));
        let run = e.play.as_mut().unwrap();
        assert!(run.advance());
        assert_eq!(run.held_len, 1);
        assert_eq!(run.plan.seq.steps[0].gap, 17);
        assert_eq!(run.plan.seq.steps[1].gap, 18);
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
    fn chord_change_preserves_common_keys_and_balances_cleanup() {
        let mut e = engine(false);
        Arc::make_mut(&mut e.settings).profiles[0].rows.push(Row {
            binding: None,
            enabled: true,
            action: Action::Tap(66),
        });
        for slot in [0, 1, 0] {
            e.signal(Signal::Trigger(slot, 1));
            assert!(e.play.as_mut().unwrap().advance());
        }
        e.signal(Signal::Emergency);
        SENT.with_borrow(|s| unsafe {
            assert_eq!(s.len(), 4);
            for (event, (k, down)) in
                s.iter()
                    .zip([(65, true), (66, true), (65, false), (66, false)])
            {
                assert_eq!(event.Anonymous.ki.wScan, input(k, down).Anonymous.ki.wScan);
                assert_eq!(
                    event.Anonymous.ki.dwFlags,
                    input(k, down).Anonymous.ki.dwFlags
                );
            }
        });
    }
    #[test]
    fn macro_respects_physical_modifier_before_and_during_playback() {
        for before in [true, false] {
            for interrupt in [true, false] {
                let mut e = engine(false);
                let row = &mut Arc::make_mut(&mut e.settings).profiles[0].rows[0];
                row.binding = Some(Hotkey { key: 120, mods: 0 });
                row.action = Action::Macro(
                    vec![
                        Event {
                            key: 162,
                            down: true,
                            ms: 0,
                        },
                        Event {
                            key: 65,
                            down: true,
                            ms: 0,
                        },
                        Event {
                            key: 65,
                            down: false,
                            ms: 5,
                        },
                        Event {
                            key: 162,
                            down: false,
                            ms: 0,
                        },
                    ]
                    .into(),
                );
                hooks::simulate_physical(162, before);
                e.signal(Signal::Trigger(0, 1));
                let run = e.play.as_mut().unwrap();
                assert!(run.advance());
                hooks::simulate_physical(162, !before);
                if !interrupt {
                    assert!(run.advance());
                }
                drop(e);
                hooks::simulate_physical(162, false);
                SENT.with_borrow(|s| unsafe {
                    assert_eq!(s.len(), if before { 2 } else { 3 });
                    assert!(s.iter().all(|x| x.Anonymous.ki.wScan
                        != input(162, false).Anonymous.ki.wScan
                        || x.Anonymous.ki.dwFlags & KEYEVENTF_KEYUP == 0));
                });
            }
        }
    }
    #[test]
    #[ignore = "wall-clock smoke measurement, fake output"]
    fn measure_default_period() {
        let mut e = engine(false);
        Arc::make_mut(&mut e.settings).profiles[0].rows[0].action = Action::Tap(b'1');
        e.signal(Signal::Trigger(0, 1));
        let run = e.play.as_mut().unwrap();
        let mut timer = Timer::new();
        let mut times = Vec::with_capacity(501);
        let mut presses = Vec::with_capacity(500);
        let mut rests = Vec::with_capacity(500);
        let mut released = None;
        while times.len() < 501 {
            while Instant::now() < run.due {
                timer.wait(Some(run.due), None);
            }
            let now = Instant::now();
            if run.cursor == 0 {
                if let Some(up) = released {
                    rests.push(now.duration_since(up).as_micros());
                }
                times.push(now);
            } else {
                presses.push(now.duration_since(*times.last().unwrap()).as_micros());
                released = Some(now);
            }
            assert!(run.advance());
        }
        let mut gaps: Vec<_> = times
            .windows(2)
            .map(|x| (x[1] - x[0]).as_micros())
            .collect();
        gaps.sort_unstable();
        println!(
            "500 periods in {:?}, median {} us, p95 {} us, max {} us",
            times[500] - times[0],
            gaps[249],
            gaps[474],
            gaps[499]
        );
        presses.sort_unstable();
        rests.sort_unstable();
        println!("median down {} us, rest {} us", presses[249], rests[249]);
        e.stop(None);
        SENT.with_borrow(|s| unsafe {
            assert_eq!(s.len(), 1002);
            for (i, event) in s.iter().enumerate() {
                let key = event.Anonymous.ki;
                assert_eq!(key.wVk, 0);
                assert_eq!(key.wScan, s[0].Anonymous.ki.wScan);
                assert_eq!(
                    key.dwFlags,
                    KEYEVENTF_SCANCODE | if i % 2 == 1 { KEYEVENTF_KEYUP } else { 0 }
                );
            }
            println!("digit 1 scan: {:#04x}", s[0].Anonymous.ki.wScan);
        });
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
