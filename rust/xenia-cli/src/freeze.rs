//! Tells, when the picture has stood still for a while, where everything is: the only trace a
//! title that stops leaves behind.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use xenia_core::{GuestAddress, KernelRuntime};

/// Titles load for a few seconds without a new picture.
const PATIENCE: Duration = Duration::from_secs(8);
/// Before the first picture, the discs of slow hosts included.
const STARTING: Duration = Duration::from_secs(30);
/// Reports per freeze: what differs between them still moves.
const REPORTS: u32 = 3;
const LOG_LIMIT: u64 = 4 << 20;

pub struct FreezeWatch {
    swaps: u64,
    since: Instant,
    reports: u32,
}

impl FreezeWatch {
    pub fn new() -> Self {
        Self {
            swaps: 0,
            since: Instant::now(),
            reports: 0,
        }
    }

    /// Whether a report is due, given how many frames the title has shown.
    pub fn is_due(&mut self, swaps: u64) -> bool {
        if swaps != self.swaps {
            if self.reports > 0 {
                eprintln!("xenia-rust: the picture moves again");
            }
            *self = Self {
                swaps,
                ..Self::new()
            };
            return false;
        }
        let patience = if swaps == 0 { STARTING } else { PATIENCE };
        let due = self.reports < REPORTS && self.since.elapsed() >= patience * (self.reports + 1);
        self.reports += u32::from(due);
        due
    }

    /// Prints the state and adds it to `~/.cache/xenia-rust/freeze.log`.
    pub fn report(&self, runtime: &KernelRuntime, process: u32, first_thread: u32) {
        let text = describe(runtime, process, first_thread);
        eprintln!(
            "xenia-rust: no new picture for {} s\n{text}",
            self.since.elapsed().as_secs()
        );
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let path = PathBuf::from(home).join(".cache/xenia-rust/freeze.log");
        let old = fs::metadata(&path).map_or(0, |data| data.len());
        let written = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                fs::OpenOptions::new()
                    .create(true)
                    .write(true)
                    .append(old < LOG_LIMIT)
                    .truncate(old >= LOG_LIMIT)
                    .open(&path)
            })
            .and_then(|mut file| {
                let when = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |time| time.as_secs());
                let swaps = self.swaps;
                std::io::Write::write_all(
                    &mut file,
                    format!(
                        "== {when}, frame {swaps}, report {}\n{text}\n",
                        self.reports
                    )
                    .as_bytes(),
                )
            });
        match written {
            Ok(()) => eprintln!("xenia-rust: written to {}", path.display()),
            Err(error) => eprintln!("xenia-rust: {}: {error}", path.display()),
        }
    }
}

fn describe(runtime: &KernelRuntime, process: u32, first_thread: u32) -> String {
    let read = |address: u32| {
        runtime
            .processes
            .read_memory(process, GuestAddress(address))
            .ok()
    };
    let mut text = String::new();
    let gpu = runtime.guest_gpu_state();
    // Its state is locked while it works on a batch.
    if gpu.command_thread_held_up() {
        let _ = writeln!(text, "gpu: still at work on one batch");
    } else {
        let progress = gpu.command_progress();
        let _ = writeln!(
            text,
            "gpu: busy={} read_index={} packets={} stalled={:?} list={:X?}+{:X?} at={:X?} header={:X?} words={:X?}",
            gpu.command_thread_busy(),
            progress.read_index,
            progress.packets_executed,
            progress.stalled,
            progress.indirect_base,
            progress.indirect_dwords,
            progress.indirect_position,
            progress.indirect_header,
            &progress.indirect_words[..progress.indirect_words.len().min(24)],
        );
    }
    for (lock, holder) in runtime.held_spin_locks() {
        let _ = writeln!(text, "spin lock {lock:08X} held by thread {holder}");
    }
    for id in first_thread..first_thread + 256 {
        let Some(thread) = runtime.scheduler.thread(id) else {
            continue;
        };
        let context = &thread.context;
        let _ = writeln!(
            text,
            "thread {id} {:?} cpu={} priority={} irql={} suspended={} entry={:08X} pc={:08X} lr={:08X} r3-r8={:08X?}",
            thread.state,
            thread.active_cpu,
            thread.priority,
            runtime.current_irql(id),
            thread.suspend_count,
            thread.start_address,
            context.pc,
            context.lr as u32,
            context.gpr[3..9]
                .iter()
                .map(|r| *r as u32)
                .collect::<Vec<_>>(),
        );
        // What the call is about: a lock, an event.
        let object = context.gpr[3] as u32;
        let words: Vec<_> = (0..8)
            .map_while(|at| read(object.wrapping_add(at * 4)))
            .collect();
        let own = read((context.gpr[13] as u32).wrapping_add(0x100));
        let _ = writeln!(text, "   object={own:08X?} at r3: {words:08X?}");
        // `*sp` is the caller's frame; the return address lies 8 below that.
        let mut frame = context.gpr[1] as u32;
        let mut chain = String::new();
        for _ in 0..14 {
            let Some(next) = read(frame).filter(|next| *next > frame) else {
                break;
            };
            let Some(back) = read(next.wrapping_sub(8)) else {
                break;
            };
            let _ = write!(chain, " {back:08X}");
            frame = next;
        }
        let _ = writeln!(text, "   called from{chain}");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_picture_that_stands_still_is_reported() {
        let mut watch = FreezeWatch::new();
        let long_ago = Instant::now().checked_sub(PATIENCE).unwrap();
        watch.since = long_ago;
        assert!(!watch.is_due(0), "nothing was shown yet");
        assert!(!watch.is_due(5));
        assert!(!watch.is_due(5));
        watch.since = long_ago;
        assert!(watch.is_due(5));
        assert!(!watch.is_due(5), "the next report comes later");
        assert!(!watch.is_due(6));
        assert_eq!(watch.reports, 0);
    }
}
