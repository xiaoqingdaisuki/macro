use super::*;

pub(super) struct Plan {
    pub(super) pid: u32,
    virtual_digits: bool,
    pub(super) mask: u64,
    native: Vec<INPUT>,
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
        let native = seq
            .edges
            .iter()
            .map(|&(k, d)| Self::encode(k, d, virtual_digits))
            .collect();
        Self {
            mask,
            native,
            seq,
            pid,
            virtual_digits,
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
    pub(super) held_len: usize,
    pub(super) submitted: bool,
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
            held_len: 0,
            submitted: false,
        }
    }
    pub(super) fn advance(&mut self) -> bool {
        let seq = &self.plan.seq;
        let range = seq.bounds(self.cursor);
        let native = &self.plan.native[range.clone()];
        let n = if native.is_empty() {
            0
        } else {
            output::send(native)
        };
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
        output::release(&mut self.held[..self.held_len], self.plan.virtual_digits);
    }
}
