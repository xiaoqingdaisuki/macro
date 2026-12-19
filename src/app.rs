use crate::{
    config,
    engine::{Command, Notice, Worker},
    hooks::Capture,
    model::*,
};
use std::{sync::Arc, time::Instant};
pub const PAGE: usize = 5;
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Timing {
    Gap,
    Event(usize),
}
#[derive(Default)]
pub struct Diagnostics {
    #[cfg(feature = "hid")]
    pub backend: crate::hid::Status,
    pub session_ready: bool,
    pub report: crate::diagnostics::Report,
    pub background_stage: Option<&'static str>,
    tracking_background: bool,
    pub raw_keyboard: Option<bool>,
    pub controls: u64,
    pub background: [u64; 2],
    pub last_control: Option<bool>,
    pub activations: u64,
    pub submitted: u64,
    pub sound: Option<bool>,
    pub issue: Option<&'static str>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Select(usize),
    Enable,
    Chime,
    Resume,
    Control(usize),
    Stop,
    Add,
    Record,
    Hold(bool),
    Order(bool),
    Interval(Timing),
    Diagnostics,
    Check(usize),
    Shift(usize, i32),
    Remove(usize),
    Page(usize),
    Detail(usize),
    Cancel,
    Accept,
    Dismiss,
    CloseCapture,
    Bind,
    Replace(usize),
    Finish,
    DeleteEvent(usize),
    Project,
}
pub type Rect = [i32; 4];
#[derive(Default)]
pub struct Draft {
    pub row: Option<usize>,
    pub events: Vec<Event>,
    pub binding: Option<Hotkey>,
    pub page: usize,
}
impl Draft {
    fn pair(&self, i: usize) -> usize {
        let e = self.events[i];
        if e.down {
            (i + 1..self.events.len()).find(|&j| self.events[j].key == e.key)
        } else {
            (0..i).rev().find(|&j| self.events[j].key == e.key)
        }
        .unwrap_or(i)
    }
    fn replace(&mut self, i: usize, key: Key) -> bool {
        let j = self.pair(i);
        let (start, end) = (i.min(j), i.max(j));
        if key != self.events[i].key
            && (self.events[..start]
                .iter()
                .rev()
                .find(|e| e.key == key)
                .is_some_and(|e| e.down)
                || self.events[start..end].iter().any(|e| e.key == key))
        {
            return false;
        }
        self.events[i].key = key;
        self.events[j].key = key;
        true
    }
    fn delete(&mut self, i: usize) {
        let j = self.pair(i);
        self.events.remove(i.max(j));
        if i != j {
            self.events.remove(i.min(j));
        }
        self.page = self.page.min(self.events.len().saturating_sub(1) / PAGE);
    }
}
pub struct App {
    pub worker: Worker,
    pub s: Arc<Settings>,
    pub enabled: bool,
    pub page: usize,
    pub running: u64,
    pub capture: Option<Capture>,
    pub edit: Option<(Timing, String)>,
    pub diagnostics: Diagnostics,
    pub show_diagnostics: bool,
    pub acknowledge: bool,
    pub draft: Option<Draft>,
    pub select_number: bool,
    pub warning: Option<&'static str>,
    pub buttons: Vec<(Button, Rect)>,
    pub focus: Option<usize>,
    pub dpi: i32,
    pub fonts: crate::view::Fonts,
    pub animation: Option<(Instant, f32)>,
    pub open_project: bool,
    writable: bool,
    segment_start: usize,
    replacing: Option<usize>,
    pending: Option<Button>,
}
impl App {
    pub fn new(window: usize, dpi: i32) -> Self {
        let stored = config::load();
        let writable = stored.is_ok();
        let (settings, recovered) = stored.unwrap_or_default();
        let mut a = Self {
            worker: Worker::new(window, &settings),
            s: Arc::new(settings),
            enabled: false,
            page: 0,
            running: 0,
            capture: None,
            edit: None,
            diagnostics: Diagnostics::default(),
            show_diagnostics: false,
            acknowledge: false,
            draft: None,
            select_number: false,
            warning: None,
            buttons: vec![],
            focus: None,
            dpi,
            fonts: Default::default(),
            animation: None,
            open_project: false,
            writable,
            segment_start: 0,
            replacing: None,
            pending: None,
        };
        a.sync();
        if recovered {
            a.warning = Some("配置异常，已从备份恢复，请核对方案")
        } else if !writable {
            a.warning = Some("配置读取失败，修改仅本次有效")
        }
        a
    }
    pub fn ready(&self) -> bool {
        self.profile()
            .rows
            .iter()
            .any(|r| r.enabled && r.hotkey().is_some())
    }
    pub fn profile(&self) -> &Profile {
        &self.s.profiles[self.s.selected]
    }
    fn sync(&mut self) {
        self.diagnostics.tracking_background = false;
        self.running = 0;
        self.worker.send(Command::Apply(
            self.s.clone(),
            self.enabled && self.draft.is_none() && self.edit.is_none(),
            self.draft.is_none() && self.edit.is_none(),
        ));
    }
    fn change(&mut self, f: impl FnOnce(&mut Profile)) -> bool {
        let mut next = (*self.s).clone();
        f(&mut next.profiles[next.selected]);
        if let Err(msg) = next.validate() {
            self.warning = Some(msg);
            return false;
        }
        self.s = Arc::new(next);
        self.persist();
        self.page = self
            .page
            .min(self.profile().rows.len().saturating_sub(1) / PAGE);
        true
    }
    fn persist(&mut self) {
        self.sync();
        if self.writable && config::save(&self.s).is_err() {
            self.warning = Some("配置保存失败")
        }
    }
    fn capture(&mut self, c: Capture) {
        let recorder = if c == Capture::Record {
            let d = self.draft.as_ref().unwrap();
            self.segment_start = d.events.len();
            match Recorder::resume(&d.events, self.profile().interval) {
                Ok(recorder) => recorder,
                Err(msg) => {
                    self.warning = Some(msg);
                    return;
                }
            }
        } else {
            Recorder::default()
        };
        self.running = 0;
        self.capture = Some(c);
        self.worker.send(Command::Capture(c, recorder));
    }
    fn cancel_segment(&mut self) {
        self.pending = None;
        self.capture = None;
        if let Some(d) = &mut self.draft
            && (self.segment_start > 0 || d.row.is_some())
        {
            d.events.truncate(self.segment_start);
            d.page = d.events.len().saturating_sub(1) / PAGE;
        } else {
            self.draft = None
        }
        self.sync();
    }
    fn commit(&mut self) {
        let d = self.draft.as_ref().unwrap();
        if d.events.is_empty() {
            self.warning = Some("请先录制按键");
            return;
        }
        if d.binding.is_none() {
            self.pending = Some(Button::Accept);
            self.capture(Capture::Trigger);
            return;
        }
        let row = d.row;
        let entry = Row {
            enabled: row.is_none_or(|i| self.profile().rows[i].enabled),
            binding: d.binding,
            action: Action::Macro(d.events.clone().into()),
        };
        if self.change(|p| {
            if let Some(i) = row {
                p.rows[i] = entry
            } else {
                p.rows.push(entry)
            }
        }) {
            self.draft = None;
            self.page = row.unwrap_or(self.profile().rows.len() - 1) / PAGE;
            self.sync()
        }
    }
    pub fn position(&self) -> f32 {
        let to = self.enabled as u8 as f32;
        if let Some((start, from)) = self.animation {
            let t = (start.elapsed().as_secs_f32() / 0.16).min(1.);
            from + (to - from) * t * t * (3. - 2. * t)
        } else {
            to
        }
    }
    pub fn receive(&mut self) {
        while let Ok(n) = self.worker.rx.try_recv() {
            match n {
                Notice::Disarmed | Notice::Failed => {
                    self.diagnostics.tracking_background = false;
                    self.enabled = false;
                    self.running = 0;
                    self.capture = None;
                    self.edit = None;
                    self.draft = None;
                    self.pending = None;
                    self.replacing = None;
                    self.animation = None;
                    if matches!(n, Notice::Failed) {
                        self.show_diagnostics = false;
                        self.warning = Some("监听失败，已停止");
                        self.diagnostics.issue = self.warning
                    }
                }
                Notice::Snapshot(report) => self.diagnostics.report = report,
                #[cfg(feature = "hid")]
                Notice::Backend(status) => self.diagnostics.backend = status,
                Notice::RawKeyboard(active) => self.diagnostics.raw_keyboard = Some(active),
                Notice::Enable(on, background) => {
                    self.diagnostics.tracking_background = on && background;
                    if self.diagnostics.tracking_background {
                        self.diagnostics.background_stage = Some("已启用，等待执行键");
                    }
                    if background {
                        self.diagnostics.background[usize::from(!on)] += 1;
                    }
                    self.diagnostics.controls += 1;
                    self.diagnostics.last_control = Some(on);
                    self.acknowledge = true;
                    if self.enabled == on {
                        continue;
                    }
                    self.animation = Some((Instant::now(), self.position()));
                    self.enabled = on;
                    self.running = 0;
                }
                Notice::Running(mask) => {
                    if self.diagnostics.tracking_background {
                        self.diagnostics.background_stage = Some("收到执行键");
                    }
                    self.running = mask;
                    self.diagnostics.activations += 1;
                    self.diagnostics.issue = None;
                }
                Notice::Submitted => {
                    self.diagnostics.submitted += 1;
                    if self.diagnostics.tracking_background {
                        self.diagnostics.background_stage = Some("已提交回放");
                    }
                }
                Notice::Idle(msg) => {
                    self.running = 0;
                    self.pending = None;
                    if self.capture.take() == Some(Capture::Record) {
                        self.cancel_segment();
                    }
                    if msg.is_some() {
                        self.diagnostics.issue = msg;
                        self.show_diagnostics = false;
                    }
                    self.warning = msg;
                }
                Notice::Progress(event) => {
                    if self.capture == Some(Capture::Record)
                        && let Some(d) = &mut self.draft
                    {
                        d.page = d.events.len() / PAGE;
                        d.events.push(event)
                    }
                }
                Notice::Recorded(events) if self.capture == Some(Capture::Record) => {
                    self.capture = None;
                    if let Some(d) = &mut self.draft {
                        d.events = events;
                        d.page = d.events.len().saturating_sub(1) / PAGE;
                    }
                    if let Some(b) = self.pending.take() {
                        self.click(b)
                    }
                }
                Notice::Captured(c, h) if self.capture == Some(c) => {
                    self.capture = None;
                    if let Capture::Control(i) = c {
                        let mut next = (*self.s).clone();
                        next.controls[i] = h;
                        if let Err(msg) = next.validate() {
                            self.warning = Some(msg)
                        } else {
                            self.s = Arc::new(next);
                            self.persist()
                        }
                    } else if let Some(d) = &mut self.draft {
                        if c == Capture::Trigger {
                            d.binding = Some(h);
                            if self.pending.take() == Some(Button::Accept) {
                                self.commit()
                            }
                        } else if let Some(i) = self.replacing.take()
                            && !d.replace(i, h.key)
                        {
                            self.warning = Some("该键在此期间已按下")
                        }
                    } else if self.change(|p| {
                        p.rows.push(Row {
                            enabled: true,
                            binding: None,
                            action: Action::Tap(h.key),
                        })
                    }) {
                        self.page = (self.profile().rows.len() - 1) / PAGE;
                    }
                }
                _ => {}
            }
        }
    }
    pub fn click(&mut self, b: Button) {
        use Button::*;
        if self.worker.finished() && !matches!(b, Dismiss | Stop | Project | Diagnostics) {
            self.warning = Some("监听线程已退出，请重启程序");
            return;
        }
        self.focus = None;
        if self.warning.is_some() && !matches!(b, Dismiss | Stop) {
            return;
        }
        self.warning = None;
        if self.capture == Some(Capture::Record)
            && matches!(b, Replace(_) | Interval(_) | DeleteEvent(_) | Bind)
        {
            self.pending = Some(b);
            self.worker.send(Command::Finish);
            return;
        }
        if self.capture.is_some() && !matches!(b, Stop | Finish | Accept | Cancel | CloseCapture) {
            return;
        }
        match b {
            Diagnostics => {
                self.show_diagnostics = true;
                self.worker.send(Command::Inspect);
            }
            Project => self.open_project = true,
            Select(i) => {
                if i == self.s.selected {
                    return;
                }
                self.page = 0;
                Arc::make_mut(&mut self.s).selected = i;
                self.persist();
            }
            Control(i) => self.capture(Capture::Control(i)),
            Chime => {
                let state = !self.s.chime;
                Arc::make_mut(&mut self.s).chime = state;
                if self.writable && config::save(&self.s).is_err() {
                    self.warning = Some("提示音设置保存失败")
                }
            }
            Resume => {
                self.pending = None;
                self.capture(Capture::Record)
            }
            Enable => {
                self.animation = Some((Instant::now(), self.position()));
                self.enabled = !self.enabled;
                self.sync()
            }
            CloseCapture => {
                self.capture = None;
                self.pending = None;
                self.replacing = None;
                self.sync();
            }
            Cancel if self.capture == Some(Capture::Record) => self.cancel_segment(),
            Stop | Cancel => {
                if b == Stop {
                    self.enabled = false;
                    self.animation = None
                }
                if self.edit.take().is_none() || b == Stop {
                    self.draft = None;
                    self.capture = None;
                    self.replacing = None
                }
                self.sync()
            }
            Add | Record => {
                if self.profile().rows.len() >= MAX_ROWS {
                    self.warning = Some("方案最多 64 项");
                    return;
                }
                if b == Record {
                    self.draft = Some(Draft::default());
                    self.pending = None;
                    self.sync();
                    self.capture(Capture::Record)
                } else {
                    self.capture(Capture::Add)
                }
            }
            Bind => self.capture(Capture::Trigger),
            Replace(i) => {
                self.replacing = Some(i);
                self.capture(Capture::Add)
            }
            DeleteEvent(i) => self.draft.as_mut().unwrap().delete(i),
            Finish => {
                self.pending = None;
                self.worker.send(Command::Finish)
            }
            Accept => {
                if let Some((target, v)) = self.edit.take() {
                    if let Ok(ms) = v.parse::<u32>()
                        && ms <= MAX_MS
                        && (ms > 0 || target != Timing::Gap)
                    {
                        match target {
                            Timing::Event(i) => self.draft.as_mut().unwrap().events[i].ms = ms,
                            Timing::Gap => {
                                self.change(|p| p.interval = ms);
                            }
                        }
                    } else {
                        self.edit = Some((target, v));
                        self.select_number = true;
                        self.warning = Some(if target != Timing::Gap {
                            "请输入 0 至 60000 之间的整数"
                        } else {
                            "请输入 1 至 60000 之间的整数"
                        });
                    }
                } else if self.capture == Some(Capture::Record) {
                    self.pending = Some(Accept);
                    self.worker.send(Command::Finish)
                } else if self.draft.is_some() {
                    self.commit()
                }
            }
            Hold(v) if v == self.profile().hold => {}
            Order(v) if v == self.profile().simultaneous => {}
            Hold(v) => {
                self.change(|p| p.hold = v);
            }
            Order(v) => {
                self.change(|p| p.simultaneous = v);
            }
            Interval(i) => {
                let ms = match i {
                    Timing::Gap => self.profile().interval,
                    Timing::Event(j) => self.draft.as_ref().unwrap().events[j].ms,
                };
                self.edit = Some((i, ms.to_string()));
                self.select_number = true;
                self.sync()
            }
            Check(i) => {
                self.change(|p| p.rows[i].enabled = !p.rows[i].enabled);
            }
            Shift(i, d) => {
                let j = i.saturating_add_signed(d as isize);
                self.change(|p| p.rows.swap(i, j));
                self.page = j / PAGE
            }
            Remove(i) => {
                self.change(|p| {
                    p.rows.remove(i);
                });
            }
            Page(i) => {
                if let Some(d) = &mut self.draft {
                    d.page = i
                } else {
                    self.page = i
                }
            }
            Detail(i) => {
                let r = &self.profile().rows[i];
                if let Action::Macro(es) = &r.action {
                    self.draft = Some(Draft {
                        row: Some(i),
                        events: es.to_vec(),
                        binding: r.binding,
                        page: 0,
                    });
                    self.sync()
                }
            }
            Dismiss => self.show_diagnostics = false,
        }
    }
    pub fn handles_key(&self, k: usize) -> bool {
        if self.warning.is_some() || self.show_diagnostics {
            return matches!(k, 13 | 27 | 32);
        }
        if self.capture.is_some() {
            return false;
        }
        if self.edit.is_some() {
            return matches!(k,8|9|13|27|46|48..=57|96..=105) || self.focus.is_some();
        }
        matches!(k, 9 | 27) || (matches!(k, 13 | 32) && self.focus.is_some())
    }
    pub fn key(&mut self, k: usize, shift: bool) {
        if self.warning.is_some() || self.show_diagnostics {
            if matches!(k, 13 | 27 | 32) {
                self.click(Button::Dismiss)
            }
            return;
        }
        if self.capture.is_some() {
            return;
        }
        if self.edit.is_some() && k == 9 {
            self.focus = Some(match (self.focus, shift) {
                (None, false) => 1,
                (None, true) => 2,
                (Some(i), true) => (i + 2) % 3,
                (Some(i), false) => (i + 1) % 3,
            });
            return;
        }
        if self.edit.is_some()
            && matches!(k, 13 | 32)
            && let Some(i) = self.focus
            && let Some(&(b, _)) = self.buttons.get(i)
        {
            self.click(b);
            return;
        }
        if let Some((_, s)) = &mut self.edit {
            self.focus = None;
            if self.select_number && matches!(k,8|46|48..=57|96..=105) {
                s.clear();
                self.select_number = false
            }
            match k {
                46 => s.clear(),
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
            27 => self.click(if self.draft.is_some() {
                Button::Cancel
            } else {
                Button::Stop
            }),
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_edits_keep_delays_and_reject_overlapping_keys() {
        let mut d = Draft {
            events: vec![
                Event {
                    key: 65,
                    down: true,
                    ms: 0,
                },
                Event {
                    key: 66,
                    down: true,
                    ms: 30,
                },
                Event {
                    key: 66,
                    down: false,
                    ms: 21,
                },
                Event {
                    key: 65,
                    down: false,
                    ms: 50,
                },
            ],
            ..Default::default()
        };
        assert!(!d.replace(2, 65));
        assert!(!d.replace(0, 66));
        assert!(d.replace(2, 67));
        assert_eq!(d.events[1].key, 67);
        assert_eq!(d.events[2].ms, 21);
        d.delete(1);
        assert_eq!(d.events.len(), 2);
        assert_eq!(d.events[1].key, 65);
    }
}
