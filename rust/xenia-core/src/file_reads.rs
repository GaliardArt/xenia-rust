//! Reads of host files that do not hold up the kernel.
//!
//! A title loads while it plays, from a disc whose host file may lie on a slow disk. What the
//! host already has in memory is read on the spot; the rest is read by threads of its own, and
//! only the guest thread that asked waits for it.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Few: the disk serves one at a time anyway.
const READERS: usize = 3;

/// A range of a host file.
pub(crate) struct Range {
    pub file: Arc<File>,
    pub offset: u64,
    pub length: usize,
}

impl Range {
    /// The bytes, however long it takes.
    pub fn read(&self) -> Option<Vec<u8>> {
        let mut bytes = vec![0; self.length];
        self.file.read_exact_at(&mut bytes, self.offset).ok()?;
        Some(bytes)
    }

    /// The bytes, if the host has all of them in memory. Asking first is what keeps this from
    /// waiting: a read that "must not wait" (`RWF_NOWAIT`) starts reading ahead, and waits for
    /// room in the disk's queue.
    pub fn read_cached(&self) -> Option<Vec<u8>> {
        self.is_cached().then(|| self.read()).flatten()
    }

    fn is_cached(&self) -> bool {
        /// `cachestat(2)`, Linux 6.5; the same number on every architecture.
        const CACHESTAT: libc::c_long = 451;
        const PAGE: u64 = 4096;
        if self.length == 0 {
            return true;
        }
        let range = [self.offset, self.length as u64];
        // Pages in the cache, then dirty, in writeback, evicted and recently evicted ones.
        let mut pages = [0_u64; 5];
        // SAFETY: both arguments have the layout of the kernel's structures and outlive the call.
        let status = unsafe {
            libc::syscall(
                CACHESTAT,
                self.file.as_raw_fd(),
                range.as_ptr(),
                pages.as_mut_ptr(),
                0,
            )
        };
        let first = self.offset / PAGE;
        let last = (self.offset + self.length as u64 - 1) / PAGE;
        status == 0 && pages[0] > last - first
    }

    /// Has the host read the surroundings too: titles lay out their files so that what they need
    /// next lies behind, and most of their reads are far smaller than what a disk reads between
    /// two movements.
    fn read_ahead(&self) {
        const AHEAD: u64 = 1 << 20;
        let start = self.offset & !(AHEAD / 4 - 1);
        let (Ok(start), Ok(length)) = (libc::off_t::try_from(start), libc::off_t::try_from(AHEAD))
        else {
            return;
        };
        // SAFETY: a hint about an open file; no memory is involved.
        unsafe {
            libc::posix_fadvise(
                self.file.as_raw_fd(),
                start,
                length,
                libc::POSIX_FADV_WILLNEED,
            )
        };
    }
}

/// Who asked for what: thread, handle, guest buffer and length.
pub(crate) type ReadKey = (u32, u32, u32, usize);

/// `None` inside: the read failed.
type Results = Arc<Mutex<HashMap<ReadKey, Option<Option<Vec<u8>>>>>>;
type Jobs = Sender<(ReadKey, Range)>;

/// How a read asked for earlier stands.
pub(crate) enum Progress {
    Unknown,
    Reading,
    Done(Option<Vec<u8>>),
}

#[derive(Clone, Default)]
pub(crate) struct FileReads {
    results: Results,
    jobs: Arc<Mutex<Option<Jobs>>>,
}

impl FileReads {
    /// Starts a read; `done` is called, on another thread, when [`Self::progress`] has it.
    pub fn start(&self, key: ReadKey, range: Range, done: impl Fn() + Clone + Send + 'static) {
        self.results
            .lock()
            .expect("file reads poisoned")
            .insert(key, None);
        let mut jobs = self.jobs.lock().expect("file reads poisoned");
        let sender = jobs.get_or_insert_with(|| {
            let (sender, receiver) = channel::<(ReadKey, Range)>();
            let receiver = Arc::new(Mutex::new(receiver));
            for index in 0..READERS {
                let (receiver, results) = (Arc::clone(&receiver), Arc::clone(&self.results));
                let done = done.clone();
                std::thread::Builder::new()
                    .name(format!("disc-{index}"))
                    .spawn(move || serve(&receiver, &results, &done))
                    .expect("the host has room for a thread");
            }
            sender
        });
        sender
            .send((key, range))
            .expect("the readers live as long as the sender");
    }

    /// Takes the result once it is there.
    pub fn progress(&self, key: &ReadKey) -> Progress {
        let mut results = self.results.lock().expect("file reads poisoned");
        match results.get(key) {
            None => Progress::Unknown,
            Some(None) => Progress::Reading,
            Some(Some(_)) => Progress::Done(results.remove(key).flatten().flatten()),
        }
    }
}

fn serve(jobs: &Mutex<Receiver<(ReadKey, Range)>>, results: &Results, done: &impl Fn()) {
    loop {
        let job = jobs.lock().expect("file reads poisoned").recv();
        let Ok((key, range)) = job else {
            return;
        };
        let start = std::time::Instant::now();
        if range.length < 1 << 20 {
            range.read_ahead();
        }
        let bytes = range.read();
        crate::stall::note("background: disc", range.length as u64, start.elapsed());
        results
            .lock()
            .expect("file reads poisoned")
            .insert(key, Some(bytes));
        done();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_is_done_elsewhere_and_taken_once() {
        let path = std::env::temp_dir().join(format!("xenia-reads-{}", std::process::id()));
        std::fs::write(&path, b"0123456789").unwrap();
        let file = Arc::new(File::open(&path).unwrap());
        std::fs::remove_file(&path).unwrap();
        let range = |offset, length| Range {
            file: Arc::clone(&file),
            offset,
            length,
        };
        if let Some(bytes) = range(2, 3).read_cached() {
            assert_eq!(bytes, b"234");
        }
        assert_eq!(range(8, 3).read_cached(), None, "past the end");
        let reads = FileReads::default();
        let (good, bad) = ((1, 2, 3, 4), (5, 2, 3, 4));
        assert!(matches!(reads.progress(&good), Progress::Unknown));
        let (sender, receiver) = channel();
        let done = move || sender.send(()).unwrap();
        reads.start(good, range(1, 4), done.clone());
        reads.start(bad, range(8, 4), done);
        receiver.recv().unwrap();
        receiver.recv().unwrap();
        assert!(matches!(reads.progress(&good), Progress::Done(Some(bytes)) if bytes == b"1234"));
        assert!(matches!(reads.progress(&good), Progress::Unknown));
        assert!(matches!(reads.progress(&bad), Progress::Done(None)));
    }
}
