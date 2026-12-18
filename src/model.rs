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
    Macro(std::sync::Arc<[Event]>),
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Row {
    pub enabled: bool,
    pub action: Action,
    #[serde(default)]
    pub binding: Option<Hotkey>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Profile {
    pub hold: bool,
    pub simultaneous: bool,
    pub interval: u32,
    pub rows: Vec<Row>,
}

impl Row {
    pub fn hotkey(&self) -> Option<Hotkey> {
        match self.action {
            Action::Tap(key) => Some(Hotkey { key, mods: 0 }),
            Action::Macro(_) => self.binding,
        }
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Settings {
    #[serde(default = "default_chime")]
    pub chime: bool,
    #[serde(default = "default_controls")]
    pub controls: [Hotkey; 2],
    pub profiles: [Profile; 4],
    #[serde(default)]
    pub selected: usize,
}
fn default_chime() -> bool {
    true
}
fn default_controls() -> [Hotkey; 2] {
    [114, 115].map(|key| Hotkey { key, mods: 0 })
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            chime: default_chime(),
            controls: default_controls(),
            profiles: std::array::from_fn(|_| Profile {
                hold: false,
                simultaneous: true,
                interval: 5,
                rows: vec![],
            }),
            selected: 0,
        }
    }
}
impl Settings {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.selected >= 4 {
            return Err("方案无效");
        }
        if self.controls[0] == self.controls[1] {
            return Err("启用和停止不能使用相同快捷键");
        }
        for h in self.controls {
            if !valid(h.key)
                || matches!(h.key, 1 | 2 | ESC)
                || modifier(h.key) != 0
                || h.mods > 15
                || h.key == F12 && h.mods & 5 == 5
            {
                return Err("请使用其他按键或组合键");
            }
        }
        for p in &self.profiles {
            if !(1..=MAX_MS).contains(&p.interval) || p.rows.len() > MAX_ROWS {
                return Err("执行参数无效");
            }
            let mut used = Vec::new();
            for r in &p.rows {
                if let Some(h) = r.hotkey() {
                    if !valid(h.key)
                        || h.mods > 15
                        || h.mods & modifier(h.key) != 0
                        || h.key == F12 && h.mods & 5 == 5
                    {
                        return Err("绑定键不可用");
                    }
                    if r.enabled {
                        if self.controls.contains(&h) {
                            return Err("与启用或停止快捷键冲突");
                        }
                        if used.contains(&h) {
                            return Err("按键重复，请重新绑定");
                        }
                        used.push(h)
                    }
                }
                match &r.action {
                    Action::Tap(k) => {
                        if !valid(*k) {
                            return Err("不支持这个按键");
                        }
                    }
                    Action::Macro(events) => {
                        let mut held = [false; 256];
                        if events.is_empty() || events.len() > MAX_EVENTS {
                            return Err("录制长度无效");
                        }
                        let mut duration = 0;
                        for e in events.iter() {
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
    pub events: Vec<Event>,
    offset: u32,
    gap: u32,
    start: Option<u32>,
    last: u32,
    held: Vec<Key>,
}
impl Recorder {
    pub fn resume(events: &[Event], interval: u32) -> Result<Self, &'static str> {
        if events.len() + 2 > MAX_EVENTS {
            return Err("已达到 1024 个事件上限");
        }
        let gap = if events.is_empty() { 0 } else { interval };
        let offset = events.iter().map(|e| e.ms).sum::<u32>() + gap;
        if offset >= MAX_MS {
            return Err("剩余时长不足，请缩短间隔或删除事件");
        }
        Ok(Self {
            events: events.to_vec(),
            offset,
            gap,
            ..Default::default()
        })
    }
    pub fn remaining(&self) -> u32 {
        MAX_MS - self.offset
    }

    pub fn push(&mut self, key: Key, down: bool, time: u32) -> bool {
        if self.held.contains(&key) == down {
            return true;
        }
        // Window fallback messages may arrive after a newer hook event.
        let time = if self.start.is_some() && (time.wrapping_sub(self.last) as i32) < 0 {
            self.last
        } else {
            time
        };
        // A resumed segment starts one configured interval after the previous one.
        if self.start.is_none() {
            self.last = time.wrapping_sub(self.gap);
        }
        let start = *self.start.get_or_insert(time.wrapping_sub(self.offset));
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

// Steps index contiguous edges. A macro has at most MAX_EVENTS edges.
pub struct Step {
    pub end: usize,
    pub gap: u32,
    pub mouse_down: bool,
}
pub struct Sequence {
    pub edges: Vec<(Key, bool)>,
    pub steps: Vec<Step>,
}
impl Sequence {
    fn finish_step(&mut self, gap: u32) {
        let start = self.steps.last().map_or(0, |s| s.end);
        let mouse_down = self.edges[start..].iter().any(|&(k, d)| d && mouse(k));
        self.steps.push(Step {
            end: self.edges.len(),
            gap,
            mouse_down,
        });
    }
    pub fn bounds(&self, i: usize) -> std::ops::Range<usize> {
        let start = if i == 0 { 0 } else { self.steps[i - 1].end };
        start..self.steps[i].end
    }
}
pub fn compile(p: &Profile, mask: u64) -> Sequence {
    // One interval is down-to-down. At 1 ms both edges share one submission.
    let press = (p.interval / 2).min(30);
    let rest = p.interval - press;
    let mut seq = Sequence {
        edges: Vec::new(),
        steps: Vec::new(),
    };
    let mut chord = [0; MAX_ROWS];
    let mut count = 0;
    for (i, row) in p.rows.iter().enumerate() {
        if !row.enabled || mask & (1 << i) == 0 {
            continue;
        }
        match &row.action {
            Action::Tap(k) if p.simultaneous => {
                chord[count] = *k;
                count += 1;
            }
            Action::Tap(k) => {
                seq.edges.push((*k, true));
                if press != 0 {
                    seq.finish_step(press);
                }
                seq.edges.push((*k, false));
                seq.finish_step(rest);
            }
            Action::Macro(events) => {
                seq.edges.reserve(events.len());
                seq.steps.reserve(events.len() + 1);
                for e in events.iter() {
                    if e.ms != 0 {
                        seq.finish_step(e.ms)
                    }
                    seq.edges.push((e.key, e.down));
                }
                seq.finish_step(p.interval);
            }
        }
    }
    if count > 0 {
        seq.edges.reserve(count * 2);
        seq.edges.extend(chord[..count].iter().map(|&k| (k, true)));
        if press != 0 {
            seq.finish_step(press);
        }
        seq.edges
            .extend(chord[..count].iter().rev().map(|&k| (k, false)));
        seq.finish_step(rest);
    }
    seq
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
        s.profiles[0].rows.push(Row {
            enabled: true,
            action: Action::Macro(vec![].into()),
            binding: Some(Hotkey { key: F12, mods: 7 }),
        });
        assert!(s.validate().is_err());
    }
    #[test]
    fn resume_preserves_edits_excludes_pause_and_caps_total() {
        let mut r = Recorder::default();
        r.push(65, true, 100);
        r.push(65, false, 200);
        let mut previous = r.finish(201);
        previous[1].ms = 88;
        let mut r = Recorder::resume(&previous, 5).unwrap();
        assert_eq!(r.remaining(), 60000 - 93);
        r.push(66, true, 99000);
        let next = r.finish(99050);
        assert_eq!(&next[..2], previous);
        assert_eq!((next[2].ms, next[3].ms), (5, 50));
        assert_eq!(Recorder::resume(&next, 5).unwrap().finish(99), next);
        assert!(Recorder::resume(&next, 60000).is_err());
        assert!(Recorder::resume(&vec![next[0]; MAX_EVENTS], 5).is_err());
    }
    #[test]
    fn older_profiles_enable_sound_by_default() {
        let mut json = serde_json::to_value(Settings::default()).unwrap();
        json.as_object_mut().unwrap().remove("chime");
        assert!(serde_json::from_value::<Settings>(json).unwrap().chime);
    }
    #[test]
    fn default_profile_and_control_conflicts() {
        let mut s = Settings::default();
        assert!(
            s.profiles
                .iter()
                .all(|p| !p.hold && p.simultaneous && p.interval == 5)
        );
        assert_eq!(s.controls.map(|h| h.key), [114, 115]);
        s.profiles[3].rows.push(Row {
            enabled: true,
            action: Action::Tap(114),
            binding: None,
        });
        assert!(s.validate().is_err());
        s.controls[0].mods = 1;
        assert!(s.validate().is_ok());
        s.controls[1] = s.controls[0];
        assert!(s.validate().is_err());
    }
    #[test]
    fn interval_covers_both_press_and_release() {
        let mut p = Settings::default().profiles[0].clone();
        p.rows = [65, 66]
            .map(|k| Row {
                binding: None,
                enabled: true,
                action: Action::Tap(k),
            })
            .to_vec();
        for interval in [1, 2, 3, 5, 10, 35, 60, 61, 1000, 60000] {
            p.interval = interval;
            for simultaneous in [true, false] {
                p.simultaneous = simultaneous;
                let s = compile(&p, 3);
                assert!(s.steps.iter().all(|step| step.gap > 0));
                assert_eq!(
                    s.steps.iter().map(|step| step.gap).sum::<u32>(),
                    interval * if simultaneous { 1 } else { 2 }
                );
            }
        }
        p.interval = 5;
        p.simultaneous = true;
        let seq = compile(&p, 3);
        assert_eq!([seq.steps[0].gap, seq.steps[1].gap], [2, 3]);
        assert_eq!(&seq.edges[seq.bounds(0)], &[(65, true), (66, true)]);
        assert_eq!(&seq.edges[seq.bounds(1)], &[(66, false), (65, false)]);
        p.simultaneous = false;
        let seq = compile(&p, 3);
        assert_eq!(
            seq.steps.iter().map(|s| s.gap).collect::<Vec<_>>(),
            [2, 3, 2, 3]
        );
    }
    #[test]
    fn simultaneous_and_order() {
        let mut p = Settings::default().profiles[0].clone();
        p.rows = [65, 66, 67]
            .map(|k| Row {
                binding: None,
                enabled: k != 66,
                action: Action::Tap(k),
            })
            .to_vec();
        p.simultaneous = false;
        assert_eq!(compile(&p, u64::MAX).steps.len(), 4);
        p.simultaneous = true;
        assert_eq!(
            compile(&p, u64::MAX).edges,
            [(65, true), (67, true), (67, false), (65, false)]
        );
    }
    #[test]
    fn delayed_record_event_does_not_wrap_to_huge_gap() {
        let mut r = Recorder::default();
        for (k, down, t) in [
            (49, true, 10),
            (50, true, 30),
            (49, false, 29),
            (50, false, 40),
        ] {
            assert!(r.push(k, down, t));
        }
        assert_eq!(
            r.events.iter().map(|e| e.ms).collect::<Vec<_>>(),
            [0, 20, 0, 10]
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
            binding: None,
            enabled: true,
            action: Action::Macro(r.finish(30).into()),
        });
        let seq = compile(p, u64::MAX);
        assert_eq!(
            seq.steps.iter().map(|b| b.gap).collect::<Vec<_>>(),
            [10, 20, 5, 5]
        );
        assert_eq!(seq.edges[seq.bounds(3)], [(162, false)]);
        assert!(s.validate().is_ok());
    }
    #[test]
    fn invalid_config_rejected() {
        let s = Settings {
            selected: 4,
            ..Default::default()
        };
        assert!(s.validate().is_err());
        let mut s = Settings::default();
        s.profiles[0].rows.push(Row {
            binding: None,
            enabled: true,
            action: Action::Macro(
                vec![Event {
                    key: 1,
                    down: true,
                    ms: 0,
                }]
                .into(),
            ),
        });
        assert!(s.validate().is_err());
    }
}
