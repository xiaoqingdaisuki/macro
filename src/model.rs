use serde::{Deserialize, Serialize};

pub type Key = u8;
pub const PAD_ENTER: Key = 14;
pub const MAX_ROWS: usize = 64;
pub const MAX_EVENTS: usize = 1024;
pub const MAX_MS: u32 = 60000;
pub const ESC: Key = 27;
pub const F12: Key = 123;

pub fn modifier(k: Key) -> u8 {
    match k {
        162 | 163 => 1,
        160 | 161 => 2,
        164 | 165 => 4,
        91 | 92 => 8,
        _ => 0,
    }
}
pub fn valid(k: Key) -> bool {
    matches!(k,1|2|4..=6|8..=9|12..=14|19..=254) && k != 231
}
pub fn mouse(k: Key) -> bool {
    matches!(k, 1 | 2 | 4..=6)
}

#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
pub struct Hotkey {
    pub key: Key,
    pub mods: u8,
}

impl Hotkey {
    pub fn hits(self, k: Key, mods: u8) -> bool {
        self.key == k && self.mods == mods & !modifier(k)
    }
}

#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct Event {
    pub key: Key,
    pub down: bool,
    pub ms: u32,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub enum Action {
    Tap(Key),
    Macro(Vec<Event>),
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Row {
    pub enabled: bool,
    pub action: Action,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Profile {
    pub trigger: Hotkey,
    pub hold: bool,
    pub simultaneous: bool,
    pub interval: u32,
    pub rows: Vec<Row>,
}

impl Profile {
    pub fn ready(&self) -> bool {
        self.rows.iter().any(|r| r.enabled)
    }
    pub fn has_macro(&self) -> bool {
        self.rows
            .iter()
            .any(|r| matches!(r.action, Action::Macro(_)))
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Settings {
    pub profiles: [Profile; 4],
    pub pause: Hotkey,
    #[serde(default = "default_order")]
    pub order: Hotkey,
    #[serde(default)]
    pub disabled: bool,
}
fn default_order() -> Hotkey {
    Hotkey { key: 113, mods: 0 }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            profiles: [117, 118, 120, 121].map(|key| Profile {
                trigger: Hotkey { key, mods: 0 },
                hold: false,
                simultaneous: false,
                interval: 50,
                rows: vec![],
            }),
            pause: Hotkey { key: 119, mods: 0 },
            order: default_order(),
            disabled: false,
        }
    }
}

impl Settings {
    pub fn validate(&self) -> Result<(), &'static str> {
        let mut used = vec![];
        for h in [self.pause, self.order]
            .into_iter()
            .chain(self.profiles.iter().map(|p| p.trigger))
        {
            if !valid(h.key)
                || h.mods > 15
                || modifier(h.key) & h.mods != 0
                || (h.key == F12 && h.mods & 5 == 5)
            {
                return Err("该组合键不可用，请换一个按键");
            }
            if used.contains(&h) {
                return Err("快捷键已被其他方案或暂停键占用");
            }
            used.push(h);
        }
        for p in &self.profiles {
            if !(1..=MAX_MS).contains(&p.interval)
                || p.rows.len() > MAX_ROWS
                || (p.simultaneous && p.has_macro())
            {
                return Err("执行参数无效");
            }
            let mut taps = [false; 256];
            for r in &p.rows {
                match &r.action {
                    Action::Tap(k) => {
                        if !valid(*k) {
                            return Err("不支持这个按键");
                        }
                        if p.simultaneous
                            && r.enabled
                            && std::mem::replace(&mut taps[*k as usize], true)
                        {
                            return Err("同时执行时请勿重复勾选同一按键");
                        }
                    }
                    Action::Macro(events) => {
                        let mut held = [false; 256];
                        if events.is_empty() || events.len() > MAX_EVENTS {
                            return Err("录制长度无效");
                        }
                        let mut duration = 0;
                        for e in events {
                            duration += e.ms.min(MAX_MS + 1);
                            if !valid(e.key)
                                || duration > MAX_MS
                                || std::mem::replace(&mut held[e.key as usize], e.down) == e.down
                            {
                                return Err("宏事件无效");
                            }
                        }
                        if held.contains(&true) {
                            return Err("宏缺少松开事件");
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Recorder {
    events: Vec<Event>,
    start: Option<u32>,
    last: u32,
    held: Vec<Key>,
}
impl Recorder {
    pub fn push(&mut self, key: Key, down: bool, time: u32) -> bool {
        if self.held.contains(&key) == down {
            return true;
        }
        let start = *self.start.get_or_insert(time);
        if time.wrapping_sub(start) > MAX_MS
            || self.events.len() + self.held.len() + 2 > MAX_EVENTS && down
        {
            return false;
        }
        if down {
            self.held.push(key)
        } else {
            self.held.retain(|k| *k != key)
        }
        let ms = if self.events.is_empty() {
            0
        } else {
            time.wrapping_sub(self.last)
        };
        self.events.push(Event { key, down, ms });
        self.last = time;
        true
    }
    pub fn finish(mut self, time: u32) -> Vec<Event> {
        let mut ms = self.start.map_or(0, |start| {
            time.wrapping_sub(self.last)
                .min(MAX_MS.saturating_sub(self.last.wrapping_sub(start)))
        });
        for key in self.held.into_iter().rev() {
            self.events.push(Event {
                key,
                down: false,
                ms,
            });
            ms = 0;
        }
        self.events
    }
}

// Each batch is sent in a single SendInput call. The gap comes after the batch.
pub struct Batch {
    pub edges: Vec<(Key, bool)>,
    pub gap: u32,
}
pub fn compile(p: &Profile) -> Vec<Batch> {
    let mut batches = vec![];
    let mut chord = vec![];
    for r in p.rows.iter().filter(|r| r.enabled) {
        match &r.action {
            Action::Tap(k) if p.simultaneous => chord.push((*k, true)),
            Action::Tap(k) => batches.push(Batch {
                edges: vec![(*k, true), (*k, false)],
                gap: p.interval,
            }),
            Action::Macro(events) => {
                for (i, e) in events.iter().enumerate() {
                    if i == 0 || e.ms != 0 {
                        batches.push(Batch {
                            edges: vec![],
                            gap: p.interval,
                        })
                    }
                    let b = batches.last_mut().unwrap();
                    b.edges.push((e.key, e.down));
                    b.gap = events.get(i + 1).map_or(p.interval, |next| next.ms);
                }
            }
        }
    }
    if !chord.is_empty() {
        for i in (0..chord.len()).rev() {
            chord.push((chord[i].0, false))
        }
        batches.push(Batch {
            edges: chord,
            gap: p.interval,
        });
    }
    batches
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recorder_reserves_room_for_key_up() {
        let mut r = Recorder::default();
        for _ in 0..(MAX_EVENTS / 2 - 1) {
            assert!(r.push(65, true, 0));
            assert!(r.push(65, false, 0));
        }
        assert!(r.push(65, true, 0));
        assert!(!r.push(66, true, 0));
        let events = r.finish(2);
        assert_eq!(events.len(), MAX_EVENTS);
        assert!(!events.last().unwrap().down);
    }
    #[test]
    fn interval_and_hotkey_boundaries() {
        let mut s = Settings::default();
        for (ms, ok) in [(0, false), (1, true), (MAX_MS, true), (MAX_MS + 1, false)] {
            s.profiles[0].interval = ms;
            assert_eq!(s.validate().is_ok(), ok);
        }
        s.profiles[0].interval = 5;
        s.order = Hotkey { key: F12, mods: 7 };
        assert!(s.validate().is_err());
    }
    #[test]
    fn simultaneous_and_order() {
        let mut p = Settings::default().profiles[0].clone();
        p.rows = [65, 66, 67]
            .map(|k| Row {
                enabled: k != 66,
                action: Action::Tap(k),
            })
            .to_vec();
        assert_eq!(compile(&p).len(), 2);
        p.simultaneous = true;
        assert_eq!(
            compile(&p)[0].edges,
            [(65, true), (67, true), (67, false), (65, false)]
        );
    }
    #[test]
    fn recording_balances_keys_and_wraps_clock() {
        let mut r = Recorder::default();
        r.push(162, true, u32::MAX - 4);
        r.push(162, true, u32::MAX - 3);
        r.push(6, true, 5);
        r.push(6, false, 25);
        let mut s = Settings::default();
        let p = &mut s.profiles[0];
        p.rows.push(Row {
            enabled: true,
            action: Action::Macro(r.finish(30)),
        });
        let steps = compile(p);
        assert_eq!(
            steps.iter().map(|b| b.gap).collect::<Vec<_>>(),
            [10, 20, 5, 50]
        );
        assert_eq!(steps[3].edges, [(162, false)]);
        assert!(s.validate().is_ok());
    }
    #[test]
    fn invalid_config_rejected() {
        let mut s = Settings::default();
        s.profiles[0].trigger = s.pause;
        assert!(s.validate().is_err());
        let mut s = Settings::default();
        s.profiles[0].rows.push(Row {
            enabled: true,
            action: Action::Macro(vec![Event {
                key: 1,
                down: true,
                ms: 0,
            }]),
        });
        assert!(s.validate().is_err());
    }
}
