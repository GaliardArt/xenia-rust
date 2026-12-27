//! Shaders and pipelines, made without holding up the picture.
//!
//! Compiling one takes from a few to some fifty milliseconds, and a new place brings dozens at
//! once. They are made on threads of their own while the draws that need them are left out, as
//! Canary does. Compiled shaders are kept on disk (the driver does the same for its pipelines),
//! so this happens once, not at every start.

use super::translator;
use ash::vk;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

const THREADS: usize = 4;
/// Part of every key: changes whenever `translator::compile` makes something else of a text.
const VERSION: &str = concat!("1 ", env!("CARGO_PKG_VERSION"));

type Job = Box<dyn FnOnce() + Send>;

/// Threads that work through jobs in the order given.
pub struct Workers {
    jobs: Option<Sender<Job>>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Workers {
    pub fn new() -> Self {
        let (jobs, receiver) = channel::<Job>();
        let receiver = Arc::new(Mutex::new(receiver));
        let threads = (0..THREADS)
            .filter_map(|index| {
                let receiver = Arc::clone(&receiver);
                std::thread::Builder::new()
                    .name(format!("shaders-{index}"))
                    .spawn(move || work(&receiver))
                    .ok()
            })
            .collect();
        Self {
            jobs: Some(jobs),
            threads,
        }
    }

    pub fn run(&self, job: impl FnOnce() + Send + 'static) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send(Box::new(job));
        }
    }

    /// Waits for everything handed over so far; nothing runs afterwards.
    pub fn finish(&mut self) {
        self.jobs = None;
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

fn work(jobs: &Mutex<Receiver<Job>>) {
    loop {
        let job = jobs.lock().expect("shader jobs poisoned").recv();
        let Ok(job) = job else {
            return;
        };
        job();
    }
}

/// Results on their way back from the workers.
pub struct Finished<T> {
    sender: Sender<T>,
    receiver: Receiver<T>,
}

impl<T> Finished<T> {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self { sender, receiver }
    }

    pub fn sender(&self) -> Sender<T> {
        self.sender.clone()
    }

    pub fn take(&self) -> Option<T> {
        self.receiver.try_recv().ok()
    }
}

/// Compiled shaders on disk, one file each: the text's length, a checksum of the code, the text
/// and the code. The text is compared, so a file never stands for another shader.
#[derive(Clone)]
pub struct ShaderFiles {
    directory: Option<PathBuf>,
}

impl ShaderFiles {
    /// `$XDG_CACHE_HOME/xenia-rust/shaders`; without a home directory nothing is kept.
    pub fn new() -> Self {
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")));
        Self {
            directory: cache.map(|cache| cache.join("xenia-rust/shaders")),
        }
    }

    fn path(&self, wgsl: &str) -> Option<PathBuf> {
        let name = checksum(&(VERSION, wgsl));
        Some(self.directory.as_ref()?.join(format!("{name:016x}.spv")))
    }

    pub fn load(&self, wgsl: &str) -> Option<Vec<u32>> {
        let bytes = std::fs::read(self.path(wgsl)?).ok()?;
        let (length, rest) = bytes.split_first_chunk::<8>()?;
        let (sum, rest) = rest.split_first_chunk::<8>()?;
        let length = usize::try_from(u64::from_le_bytes(*length)).ok()?;
        let (text, code) = rest.split_at_checked(length)?;
        if text != wgsl.as_bytes()
            || code.is_empty()
            || code.len() % 4 != 0
            || checksum(&code) != u64::from_le_bytes(*sum)
        {
            return None;
        }
        Some(
            code.chunks_exact(4)
                .map(|word| u32::from_le_bytes(word.try_into().expect("four bytes")))
                .collect(),
        )
    }

    /// Failing to keep a shader only means compiling it again.
    pub fn store(&self, wgsl: &str, spirv: &[u32]) {
        let Some(path) = self.path(wgsl) else {
            return;
        };
        let code: Vec<u8> = spirv.iter().flat_map(|word| word.to_le_bytes()).collect();
        let mut bytes = Vec::with_capacity(16 + wgsl.len() + code.len());
        bytes.extend_from_slice(&(wgsl.len() as u64).to_le_bytes());
        bytes.extend_from_slice(&checksum(&&code[..]).to_le_bytes());
        bytes.extend_from_slice(wgsl.as_bytes());
        bytes.extend_from_slice(&code);
        let part = path.with_extension(format!("part{}", std::process::id()));
        if let Some(directory) = path.parent() {
            let _ = std::fs::create_dir_all(directory);
        }
        if std::fs::write(&part, &bytes).is_ok() && std::fs::rename(&part, &path).is_err() {
            let _ = std::fs::remove_file(&part);
        }
    }
}

fn checksum(value: &impl Hash) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Compiles a shader, keeps the result, and makes a module of it.
pub fn build(
    device: &ash::Device,
    files: &ShaderFiles,
    wgsl: &str,
) -> Result<vk::ShaderModule, translator::TranslateError> {
    let spirv = translator::compile(wgsl)?;
    files.store(wgsl, &spirv);
    module(device, &spirv)
        .ok_or_else(|| translator::TranslateError::Compile("the driver refused it".to_owned()))
}

pub fn module(device: &ash::Device, spirv: &[u32]) -> Option<vk::ShaderModule> {
    let create = vk::ShaderModuleCreateInfo::default().code(spirv);
    // SAFETY: SPIR-V that naga made, now or in an earlier run (checked by a checksum).
    unsafe { device.create_shader_module(&create, None) }.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kept_shaders_come_back_unless_the_file_is_damaged() {
        let directory = std::env::temp_dir().join(format!("xenia-shaders-{}", std::process::id()));
        let files = ShaderFiles {
            directory: Some(directory.clone()),
        };
        assert_eq!(files.load("text"), None);
        files.store("text", &[1, 2, 3]);
        assert_eq!(files.load("text"), Some(vec![1, 2, 3]));
        assert_eq!(files.load("other"), None);
        let path = files.path("text").unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        *bytes.last_mut().unwrap() ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(files.load("text"), None);
        std::fs::write(&path, &bytes[..10]).unwrap();
        assert_eq!(files.load("text"), None);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn workers_finish_what_they_were_given() {
        let mut workers = Workers::new();
        let finished = Finished::new();
        for index in 0..20 {
            let sender = finished.sender();
            workers.run(move || sender.send(index).unwrap());
        }
        workers.finish();
        let mut seen: Vec<i32> = std::iter::from_fn(|| finished.take()).collect();
        seen.sort_unstable();
        assert_eq!(seen, (0..20).collect::<Vec<_>>());
    }
}
