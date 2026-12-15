use crate::{
    config,
    engine::{Command, Notice, Worker},
    hooks::Capture,
    model::*,
};

pub const PAGE: usize = 5;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Select(usize),
    Enable,
    Stop,
    Capture(Capture),
    Hold(bool),
    Order(bool),
    Edit,
    Adjust(i32),
    Check(usize),
    Shift(usize, i32),
    Remove(usize),
    Page(usize),
    Detail(usize, usize),
    Back,
    Cancel,
    Accept,
}
pub type Rect = [i32; 4];

pub struct App {
    pub worker: Worker,
    pub s: Settings,
    pub enabled: bool,
    pub selected: usize,
    pub page: usize,
    pub running: Option<usize>,
    pub capture: Option<Capture>,
    pub detail: Option<(usize, usize)>,
    pub edit: Option<String>,
    pub status: &'static str,
    pub error: bool,
    pub buttons: Vec<(Button, Rect)>,
    pub focus: Option<usize>,
    pub dpi: i32,
    writable: bool,
}

impl App {
    pub fn new(window: usize, dpi: i32) -> Self {
        let stored = config::load();
        let writable = stored.is_ok();
        let s = stored.unwrap_or_default();
        let mut app = Self {
            worker: Worker::new(window),
            enabled: !s.disabled,
            s,
            selected: 0,
            page: 0,
            running: None,
            capture: None,
            detail: None,
            edit: None,
            status: "",
            error: false,
            buttons: vec![],
            focus: None,
            dpi,
            writable,
        };
        app.sync();
        app
    }
    pub fn profile(&self) -> &Profile {
        &self.s.profiles[self.selected]
    }
    fn sync(&mut self) {
        self.running = None;
        self.worker
            .send(Command::Apply(Box::new(self.s.clone()), self.enabled));
        if !self.writable {
            self.warn("配置读取失败，已保护原文件。本次更改仅临时有效")
        }
    }
    fn warn(&mut self, msg: &'static str) {
        self.status = msg;
        self.error = true
    }
    fn change(&mut self, f: impl FnOnce(&mut Profile)) {
        let mut next = self.s.clone();
        f(&mut next.profiles[self.selected]);
        self.commit(next)
    }
    fn commit(&mut self, next: Settings) {
        if let Err(msg) = next.validate() {
            self.warn(msg);
            return;
        }
        self.s = next;
        self.sync();
        self.save();
        self.page = self
            .page
            .min(self.profile().rows.len().saturating_sub(1) / PAGE);
    }
    fn save(&mut self) {
        if self.writable && config::save(&self.s).is_err() {
            self.warn("未能写入配置，本次更改仅临时有效")
        }
    }
    fn append(&mut self, a: Action) {
        self.change(move |p| {
            if matches!(a, Action::Macro(_)) {
                p.simultaneous = false
            }
            p.rows.push(Row {
                enabled: true,
                action: a,
            });
        });
        self.page = self.profile().rows.len().saturating_sub(1) / PAGE;
    }
    pub fn receive(&mut self) {
        while let Ok(n) = self.worker.rx.try_recv() {
            self.status = "";
            self.error = false;
            match n {
                Notice::Disarmed => {
                    self.running = None;
                    self.capture = None;
                    self.enabled = false;
                    self.s.disabled = true;
                    self.status = "紧急停止，已停用全部热键";
                    self.save();
                }
                Notice::Order => {
                    self.running = None;
                    self.edit = None;
                    self.detail = None;
                    self.click(Button::Order(!self.profile().simultaneous));
                    if !self.error {
                        self.status = "执行顺序已切换，按触发键继续"
                    }
                }
                Notice::Running(i) => {
                    self.detail = None;
                    self.edit = None;
                    self.running = Some(i);
                    self.selected = i;
                    self.page = 0;
                }
                Notice::Idle(msg) => {
                    self.running = None;
                    self.capture = None;
                    self.status = msg;
                }
                Notice::Failed => {
                    self.running = None;
                    self.enabled = false;
                    self.capture = None;
                    self.warn("按键监听启动失败，请重新启用热键")
                }
                Notice::Captured(c, h) if self.capture == Some(c) => {
                    self.capture = None;
                    match c {
                        Capture::Add => self.append(Action::Tap(h.key)),
                        Capture::Trigger => self.change(|p| p.trigger = h),
                        Capture::Pause | Capture::Order => {
                            let mut next = self.s.clone();
                            if c == Capture::Pause {
                                next.pause = h
                            } else {
                                next.order = h
                            }
                            self.commit(next)
                        }
                        Capture::Record => {}
                    }
                }
                Notice::Recorded(events) if self.capture == Some(Capture::Record) => {
                    self.capture = None;
                    if events.is_empty() {
                        self.warn("未录制到按键")
                    } else {
                        self.append(Action::Macro(events));
                        self.status = if self.error {
                            self.status
                        } else {
                            "录制完成，已按原始时序加入执行列表"
                        }
                    }
                }
                _ => {}
            }
        }
    }
    pub fn click(&mut self, b: Button) {
        use Button::*;
        self.focus = None;
        self.status = "";
        self.error = false;
        if self.edit.is_some() && !matches!(b, Cancel | Accept | Stop) {
            return;
        }
        if self.capture.is_some() && !matches!(b, Stop | Cancel) {
            return;
        }
        match b {
            Select(i) => {
                self.selected = i;
                self.page = 0;
            }
            Enable => {
                self.enabled = !self.enabled;
                self.s.disabled = !self.enabled;
                self.sync();
                self.save();
            }
            Stop | Cancel => {
                self.edit = None;
                self.detail = None;
                self.capture = None;
                self.worker.send(Command::Stop);
            }
            Capture(c) => {
                if matches!(
                    c,
                    crate::hooks::Capture::Add | crate::hooks::Capture::Record
                ) && self.profile().rows.len() >= MAX_ROWS
                {
                    self.warn("每个方案最多 64 项");
                    return;
                }
                self.running = None;
                self.capture = Some(c);
                self.worker.send(Command::Capture(c));
            }
            Hold(hold) => self.change(|p| p.hold = hold),
            Order(sim) => {
                if sim && self.profile().has_macro() {
                    self.warn("录制宏需依次执行，请先移除宏再切换");
                    return;
                }
                self.change(|p| p.simultaneous = sim)
            }
            Edit => self.edit = Some(String::new()),
            Accept => {
                if let Some(v) = self.edit.take() {
                    if let Ok(ms) = v.parse::<u32>()
                        && (1..=MAX_MS).contains(&ms)
                    {
                        self.change(|p| p.interval = ms)
                    } else {
                        self.warn("请输入 1 至 60000 之间的整数")
                    }
                }
            }
            Adjust(d) => {
                self.change(|p| p.interval = p.interval.saturating_add_signed(d).clamp(1, MAX_MS))
            }
            Check(i) => self.change(|p| p.rows[i].enabled = !p.rows[i].enabled),
            Shift(i, d) => self.change(|p| p.rows.swap(i, i.saturating_add_signed(d as isize))),
            Remove(i) => self.change(|p| {
                p.rows.remove(i);
            }),
            Page(i) => self.page = i,
            Detail(i, j) => self.detail = Some((i, j)),
            Back => self.detail = None,
        }
    }
    pub fn key(&mut self, k: usize, shift: bool) {
        if self.capture.is_some() {
            return;
        }
        if let Some(s) = self.edit.as_mut() {
            match k {
                8 => {
                    s.pop();
                }
                13 => self.click(Button::Accept),
                27 => self.click(Button::Cancel),
                48..=57 | 96..=105 if s.len() < 5 => s.push((48 + (k % 48) as u8) as char),
                _ => {}
            }
            return;
        }
        match k {
            27 if self.detail.is_some() => self.click(Button::Back),
            27 => self.click(Button::Stop),
            9 if !self.buttons.is_empty() => {
                let n = self.buttons.len();
                self.focus = Some(self.focus.map_or(if shift { n - 1 } else { 0 }, |i| {
                    if shift { (i + n - 1) % n } else { (i + 1) % n }
                }))
            }
            13 | 32 => {
                if let Some(i) = self.focus
                    && let Some(&(b, _)) = self.buttons.get(i)
                {
                    self.click(b)
                }
            }
            _ => {}
        }
    }
}
