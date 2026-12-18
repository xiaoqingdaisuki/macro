use super::*;

pub(super) struct Plan {
    pub(super) pid: u32,
    virtual_digits: bool,
    pub(super) mask: u64,
    native: Vec<INPUT>,
    emits: [bool; 256],
    macro_sequence: bool,
    chord: bool,
    pub(super) seq: Sequence,
}
impl Plan {
    pub(super) fn encode(k: Key, down: bool, virtual_digits: bool) -> INPUT {
        let mut event = input(k, down);
        if virtual_digits && k.is_ascii_digit() {
            let key = unsafe { &mut event.Anonymous.ki };
            key.wVk = k.into();
            key.dwFlags &= !KEYEVENTF_SCANCODE;
        }
        event
    }
    pub(super) fn new(p: &Profile, mask: u64, pid: u32, virtual_digits: bool) -> Self {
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
        let native = seq
            .edges
            .iter()
            .map(|&(k, d)| Self::encode(k, d, virtual_digits))
            .collect();
        Self {
            mask,
            native,
            emits,
            seq,
            pid,
            virtual_digits,
            macro_sequence,
            chord: p.simultaneous && !macro_sequence,
        }
    }
}
pub(super) struct Playback {
    pub(super) mask: u64,
    pub(super) target: usize,
    pub(super) plan: Rc<Plan>,
    pub(super) cursor: usize,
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
    pub(super) fn new(plan: Rc<Plan>, target: usize) -> Self {
        Self {
            mask: plan.mask,
            target,
            plan,
            cursor: 0,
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
        let n = output::send(native);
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
        let range = self.plan.seq.bounds(self.cursor);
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
                    std::mem::take(&mut self.borrowed[k]) || hooks::physically_held(key)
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
    pub(super) fn can_check(&self, k: Key) -> bool {
        !self.plan.emits[k as usize] || self.held[..self.held_len].contains(&k)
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
                if hooks::physically_held(key) {
                    self.relinquish(key);
                }
            }
        }
        output::release(&mut self.held[..self.held_len], self.plan.virtual_digits);
    }
}
