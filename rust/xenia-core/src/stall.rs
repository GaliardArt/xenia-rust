//! Finds what holds up the host: `XENIA_STALLS=1` prints every step that took longer than a few
//! milliseconds, and once in a while the totals by kind.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Kinds that take long without holding anything up: only their totals are printed.
const BACKGROUND: &str = "background";
const WORTH_PRINTING: Duration = Duration::from_millis(8);

#[derive(Default)]
struct Totals {
    kinds: BTreeMap<&'static str, (u64, Duration, Duration)>,
    calls: BTreeMap<u64, (u64, Duration)>,
    printed: Option<Instant>,
}

fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("XENIA_STALLS").is_some())
}

/// Runs `step` and notes how long it took under `kind`.
pub fn watch<T>(kind: &'static str, detail: u64, step: impl FnOnce() -> T) -> T {
    if !enabled() {
        return step();
    }
    let start = Instant::now();
    let result = step();
    note(kind, detail, start.elapsed());
    result
}

/// Notes a wait measured elsewhere.
pub fn note(kind: &'static str, detail: u64, took: Duration) {
    static TOTALS: Mutex<Option<Totals>> = Mutex::new(None);
    if !enabled() {
        return;
    }
    if took >= WORTH_PRINTING && !kind.starts_with(BACKGROUND) {
        eprintln!(
            "stall: {kind} {detail:#x} {:.1} ms",
            took.as_secs_f64() * 1e3
        );
    }
    let mut totals = TOTALS.lock().expect("stall totals poisoned");
    let totals = totals.get_or_insert_with(Totals::default);
    let entry = totals.kinds.entry(kind).or_default();
    entry.0 += 1;
    if kind == "system call" {
        let call = totals.calls.entry(detail).or_default();
        *call = (call.0 + 1, call.1 + took);
    }
    let entry = totals.kinds.get_mut(kind).expect("just inserted");
    entry.1 += took;
    entry.2 = entry.2.max(took);
    if totals
        .printed
        .is_none_or(|printed| printed.elapsed() > Duration::from_secs(5))
    {
        totals.printed = Some(Instant::now());
        let mut calls: Vec<_> = std::mem::take(&mut totals.calls).into_iter().collect();
        calls.sort_by_key(|(_, (_, sum))| std::cmp::Reverse(*sum));
        for (call, (count, sum)) in calls.into_iter().take(10) {
            eprintln!(
                "stalls: call {call:#x}: {count} times, {:.0} ms",
                sum.as_secs_f64() * 1e3
            );
        }
        for (kind, (count, sum, longest)) in std::mem::take(&mut totals.kinds) {
            eprintln!(
                "stalls: {kind}: {count} times, {:.0} ms in all, longest {:.1} ms",
                sum.as_secs_f64() * 1e3,
                longest.as_secs_f64() * 1e3
            );
        }
    }
}

static MARKS: Mutex<[Option<Instant>; 4]> = Mutex::new([None; 4]);

/// Starts a wait that [`since`] ends.
pub fn mark(slot: usize) {
    if enabled() {
        MARKS.lock().expect("stall marks poisoned")[slot] = Some(Instant::now());
    }
}

pub fn since(slot: usize, kind: &'static str) {
    if enabled() {
        let start = MARKS.lock().expect("stall marks poisoned")[slot].take();
        if let Some(start) = start {
            note(kind, 0, start.elapsed());
        }
    }
}
