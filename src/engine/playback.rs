use super::*;

pub(super) struct Plan {
    pub(super) pid: u32,
    pub(super) mask: u64,
    native: Vec<INPUT>,
    emits: [bool; 256],
    macro_sequence: bool,
    one_ms_taps: bool,
    chord: bool,
    pub(super) seq: Sequence,
}
impl Plan {
    pub(super) fn new(p: &Profile, mask: u64, pid: u32) -> Self {
        let seq = compile(p, mask);
        let mut emits = [false; 256];
        for &(key, _) in &seq.edges {
            emits[key as usize] = true;
        }
        let macro_sequence = p
            .rows
            .iter()
            .enumerate()
            .any(|(i, r)| mask & (1u64 << i) != 0 && matches!(r.action, Action::Macro(_)));
        let native = seq.edges.iter().map(|&(k, d)| input(k, d)).collect();
        Self {
            mask,
            native,
            emits,
            seq,
            pid,
            macro_sequence,
            one_ms_taps: !macro_sequence && p.interval == 1,
            chord: p.simultaneous && !macro_sequence,
        }
    }
}
pub(super) struct Playback {
    pub(super) driver: Option<hid::Shared>,
    pub(super) mask: u64,
    pub(super) target: usize,
    pub(super) plan: Rc<Plan>,
    pub(super) cursor: usize,
    resume_edge: usize,
    pub(super) due: Instant,
    // Validated sequences never press a virtual key twice without releasing it.
    held: [Key; 256],
    borrowed: [bool; 256],
    inherited: bool,
    pub(super) held_len: usize,
    pub(super) submitted: bool,
    pub(super) check_at: Instant,
}
impl Playback {
    pub(super) fn new(plan: Rc<Plan>, target: usize, driver: Option<hid::Shared>) -> Self {
        Self {
            driver,
            mask: plan.mask,
            target,
            plan,
            cursor: 0,
            resume_edge: 0,
            due: Instant::now(),
            held: [0; 256],
            borrowed: [false; 256],
            inherited: false,
            held_len: 0,
            submitted: false,
            check_at: Instant::now() + Duration::from_millis(100),
        }
    }
    // A changed chord retains common down keys. Only removed keys belong to
    // the outgoing plan's cleanup. Never transfer across windows or macros.
    pub(super) fn inherit(&mut self, old: &mut Self) {
        if !self.plan.chord
            || !old.plan.chord
            || self.target != old.target
            || self.plan.pid != old.plan.pid
        {
            return;
        }
        let mut removed = 0;
        for i in 0..old.held_len {
            let key = old.held[i];
            if self.plan.seq.edges.contains(&(key, true)) {
                self.held[self.held_len] = key;
                self.held_len += 1;
            } else {
                old.held[removed] = key;
                removed += 1;
            }
        }
        old.held_len = removed;
        self.inherited = self.held_len != 0;
    }
    fn relinquish(&mut self, k: Key) {
        if let Some(i) = self.held[..self.held_len].iter().rposition(|&h| h == k) {
            self.held.copy_within(i + 1..self.held_len, i);
            self.held_len -= 1;
        }
    }
    fn submit_range(&mut self, range: std::ops::Range<usize>) -> bool {
        if range.is_empty() {
            return true;
        }
        let native = &self.plan.native[range.clone()];
        let n = output::send(
            self.driver.as_ref(),
            &self.plan.seq.edges[range.clone()],
            native,
        );
        let complete = n == native.len();
        self.submitted |= n > 0;
        for i in range.take(n) {
            let (k, down) = self.plan.seq.edges[i];
            if down {
                self.held[self.held_len] = k;
                self.held_len += 1;
            } else {
                self.relinquish(k);
            }
        }
        complete
    }
    pub(super) fn advance(&mut self) -> bool {
        let mut range = self.plan.seq.bounds(self.cursor);
        let step_end = range.end;
        // Each direction change may wait for a hardware report. Yield to the
        // message pump during long zero-delay recordings so stop/focus changes
        // do not have to wait for as many as 1024 reports.
        if self.driver.is_some() && self.plan.one_ms_taps {
            // SendInput batches both edges at 1 ms. HIDMaestro requires two
            // separate reports at least 1 ms apart. Let our waitable timer
            // sleep between them instead of spinning in the SDK.
            if self.resume_edge == 0 {
                range.end = range.start + range.len() / 2;
            } else {
                range.start = self.resume_edge;
            }
        } else if self.driver.is_some() && self.plan.macro_sequence {
            range.start = range.start.max(self.resume_edge);
            range.end = step_end.min(range.start + 16);
        }
        let mut start = range.start;
        if self.inherited || self.plan.macro_sequence {
            for i in range.clone() {
                let (key, down) = self.plan.seq.edges[i];
                let k = key as usize;
                let skip = if self.inherited {
                    down && self.held[..self.held_len].contains(&key)
                } else if down {
                    self.borrowed[k] = hooks::physically_held(key);
                    self.borrowed[k]
                } else {
                    std::mem::take(&mut self.borrowed[k])
                        || (!self.uses_hid(key) && hooks::physically_held(key))
                };
                if skip {
                    if !self.submit_range(start..i) {
                        return false;
                    }
                    if !down {
                        self.relinquish(key);
                    }
                    start = i + 1;
                }
            }
            self.inherited = false;
        }
        if !self.submit_range(start..range.end) {
            return false;
        }
        if range.end < step_end {
            self.resume_edge = range.end;
            self.due = Instant::now();
            if self.plan.one_ms_taps {
                self.due += Duration::from_millis(1);
            }
            return true;
        }
        self.resume_edge = 0;
        let seq = &self.plan.seq;
        let gap = Duration::from_millis(seq.steps[self.cursor].gap.into());
        let now = Instant::now();
        self.due += gap;
        // Avoid emitting a burst after a scheduler stall.
        if self.due <= now {
            self.due = now + gap
        }
        self.cursor = (self.cursor + 1) % seq.steps.len();
        true
    }
    #[cfg(feature = "hid")]
    fn uses_hid(&self, k: Key) -> bool {
        self.driver
            .as_ref()
            .is_some_and(|driver| driver.borrow().supports(k))
    }
    #[cfg(not(feature = "hid"))]
    fn uses_hid(&self, _: Key) -> bool {
        false
    }
    pub(super) fn can_check(&self, k: Key) -> bool {
        // GetAsyncKeyState merges physical and virtual keyboards. Only the
        // device-specific Raw Input break can end a held HID trigger.
        !self.plan.emits[k as usize]
            || (!self.uses_hid(k) && self.held[..self.held_len].contains(&k))
    }
    pub(super) fn pointer_outside(&self) -> bool {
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
        if self.plan.macro_sequence {
            for i in (0..self.held_len).rev() {
                let key = self.held[i];
                // A down we submitted to our virtual device must be cleared on
                // that same device even when another keyboard now holds it.
                if !self.uses_hid(key) && hooks::physically_held(key) {
                    self.relinquish(key);
                }
            }
        }
        output::release(self.driver.as_ref(), &mut self.held[..self.held_len]);
    }
}
