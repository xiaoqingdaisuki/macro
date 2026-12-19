use super::*;
use std::cell::Cell;

thread_local! { static FAULT: Cell<bool> = const { Cell::new(false) }; }

pub(super) fn take_fault() -> bool {
    FAULT.replace(false)
}

fn system_send(events: &[INPUT]) -> usize {
    #[cfg(not(test))]
    let n = unsafe {
        SetLastError(0);
        SendInput(
            events.len() as u32,
            events.as_ptr(),
            size_of::<INPUT>() as i32,
        ) as usize
    };
    #[cfg(test)]
    let n = super::tests::submit(events);
    let failure = (n != events.len()).then(|| unsafe { GetLastError() });
    update(|r| {
        if failure.is_some() {
            r.input_error = failure;
        }
        r.accepted += n as u64;
        r.system += n as u64;
        r.rejected += (events.len() - n) as u64;
    });
    n
}

#[cfg(feature = "hid")]
pub(super) fn send(driver: Option<&hid::Shared>, edges: &[(Key, bool)], native: &[INPUT]) -> usize {
    let Some(driver) = driver else {
        return system_send(native);
    };
    let mut total = 0;
    while total < edges.len() {
        let rest = &edges[total..];
        let count = if driver.borrow().supports(rest[0].0) {
            let sent = driver.borrow_mut().submit(rest);
            update(|r| {
                r.accepted += sent as u64;
                if sent == 0 {
                    r.rejected += rest.len() as u64;
                }
            });
            sent
        } else {
            system_send(&native[total..=total])
        };
        if count == 0 {
            break;
        }
        total += count;
    }
    total
}

#[cfg(not(feature = "hid"))]
pub(super) fn send(_: Option<&hid::Shared>, _: &[(Key, bool)], native: &[INPUT]) -> usize {
    system_send(native)
}

// Retry only outstanding releases, never a down or an already accepted up.
// Three bounded passes, no delayed input after the next session starts.
pub(super) fn release(driver: Option<&hid::Shared>, held: &mut [Key]) {
    let mut pending = held.len();
    for _ in 0..3 {
        if pending == 0 {
            return;
        }
        let mut failed = 0;
        for i in (0..pending).rev() {
            let k = held[i];
            if send(driver, &[(k, false)], &[input(k, false)]) == 0 {
                failed += 1;
                held[pending - failed] = k;
            }
        }
        held.copy_within(pending - failed..pending, 0);
        pending = failed;
    }
    if pending != 0 {
        update(|r| r.release_failures += pending as u64);
        FAULT.set(true);
    }
}
