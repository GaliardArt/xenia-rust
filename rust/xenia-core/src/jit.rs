//! Recompiler from guest PowerPC code to host code, built on Cranelift.
//!
//! A *region* is the code reachable from one address through direct branches, up to a size
//! limit. Calls and returns leave the region with a tail call through a table that maps every
//! guest address to its host entry, so guest call chains never return to the dispatcher. Short
//! functions without a branch, such as those that save registers at the start of most others,
//! become part of the region that calls them.
//!
//! Registers live in [`PpcState`]; inside a basic block they are SSA values and only the changed
//! ones are written back. Everything unusual (system calls, MMIO, reservations, rare vector
//! operations) runs through the interpreter, one instruction at a time, from inside the
//! recompiled code. The interpreter therefore stays the reference for behaviour.
//!
//! Deliberate simplifications, as in Canary: floating-point status bits are not maintained, and
//! only the first page of an access that straddles two pages is checked.
#![allow(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::mem::offset_of;
use std::path::Path;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock, mpsc};
use std::time::{Duration, Instant};

use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    AbiParam, AliasRegion, Block, Endianness, Function, InstBuilder, MemFlags, SigRef, Signature,
    Type, UserFuncName, Value, types,
};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Switch};

use crate::cpu::{PPC_MSR_PR, PpcError, PpcInterpreter, PpcState, Reservation};
use crate::fast_hash::{FastSet, content_hash};
use crate::guest_arena::{
    FlatMemory, GuestArena, PAGE_COMPILED, PAGE_LOOSE_READ, PAGE_LOOSE_WRITE,
};
use crate::memory::GuestMemoryAccess;

mod lanes;
mod saved;

use saved::Saved;

const CODE_SIZE: usize = 512 << 20;
/// Host entry per guest word: 2^30 entries of 8 bytes, committed on demand.
const TABLE_SIZE: usize = 8 << 30;
/// Recompiled code contains the address of the table. Being the same in every run, it lets the
/// code be kept. Far from where the system puts things.
const TABLE_ADDRESS: usize = 0x2000_0000_0000;
const REGION_LIMIT: usize = 1200;
/// Recompiled code addresses the state from here: every general register is then within the reach
/// of a displacement of one byte, which saves three bytes of code per access.
const STATE_ORIGIN: i32 = offset_of!(PpcState, gpr) as i32 + 128;
const XER_CA: i64 = 1 << 29;
/// The longest function, its return included, that is copied to where it is called.
const LEAF_LIMIT: u32 = 24;
const RETURN: u32 = 0x4E80_0020;
/// With background compilation, code is interpreted until it has been called, or branched to,
/// this often. Most start-up code runs a few times only, and compiling a region takes as long as
/// interpreting it some hundred times.
const CALLS_BEFORE_COMPILING: u32 = 8;
const BRANCHES_BEFORE_COMPILING: u32 = 64;
/// Code inside a region, but not among its entries, is soon left for one that is. It must be
/// reached this many times as often to get a region of its own.
const VISITS_INSIDE: u32 = 64;

/// Executes the instruction at `pc` with the interpreter. Returns nonzero to leave the
/// recompiled code (the thread must stop, or execution does not continue at `pc + 4`).
pub type StepFunction = unsafe extern "C" fn(run: *mut JitRun, pc: u32, budget: i64) -> u32;

/// What the recompiled code needs besides the register state.
#[repr(C)]
pub struct JitRun {
    pub step: StepFunction,
    /// Owned by the implementor of `step`.
    pub context: *mut (),
}

struct HostRange {
    base: NonNull<u8>,
    size: usize,
}

impl HostRange {
    fn new(size: usize, protection: i32) -> Option<Self> {
        Self::at(std::ptr::null_mut(), size, protection)
    }

    /// At `wanted` if nothing is there, else anywhere.
    fn at(wanted: *mut libc::c_void, size: usize, protection: i32) -> Option<Self> {
        // SAFETY: a fresh anonymous mapping; the result is checked.
        let base = unsafe {
            libc::mmap(
                wanted,
                size,
                protection,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if base == libc::MAP_FAILED {
            return None;
        }
        // Code and table are used all over; with pages of 4 KiB many accesses miss the TLB. The
        // system may refuse.
        // SAFETY: the mapping was just made.
        unsafe { libc::madvise(base, size, libc::MADV_HUGEPAGE) };
        Some(Self {
            base: NonNull::new(base.cast()).expect("mmap returned a non-null address"),
            size,
        })
    }

    /// As the entry table: the host code for `pc`.
    fn entry(&self, pc: u32) -> *const u8 {
        debug_assert_eq!(self.size, TABLE_SIZE);
        // SAFETY: pc / 4 < 2^30, so the entry is inside the table; its entries are atomic.
        unsafe {
            &*self
                .base
                .as_ptr()
                .cast::<AtomicPtr<u8>>()
                .add((pc >> 2) as usize)
        }
        .load(Ordering::Acquire)
    }

    fn discard(&self) {
        // SAFETY: the whole range is this object's private anonymous mapping.
        unsafe { libc::madvise(self.base.as_ptr().cast(), self.size, libc::MADV_DONTNEED) };
    }
}

impl Drop for HostRange {
    fn drop(&mut self) {
        // SAFETY: base/size are the mapping created in `new`.
        unsafe { libc::munmap(self.base.as_ptr().cast(), self.size) };
    }
}

// SAFETY: plain memory; the code is only touched through the owning `Jit`, the table atomically.
unsafe impl Send for HostRange {}
// SAFETY: as above.
unsafe impl Sync for HostRange {}

type Enter = unsafe extern "C" fn(
    state: *mut PpcState,
    run: *mut JitRun,
    memory: *mut u8,
    pages: *const u8,
    budget: i64,
    pc: u32,
    entry: *const u8,
) -> i64;

impl std::fmt::Debug for Jit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Jit({} regions)", self.code().regions)
    }
}

/// Recompiled code and what makes it. Several host threads may execute it at once; code is added
/// while they run, and dropped only when none does.
pub struct Jit {
    memory: FlatMemory,
    /// The entry table, which lives as long as `code`.
    table: *const AtomicPtr<u8>,
    enter: AtomicPtr<u8>,
    /// No room for more code: it is dropped before the next run.
    full: AtomicBool,
    /// Held for reading by whoever executes recompiled code.
    executing: RwLock<()>,
    code: Mutex<Code>,
    /// Instructions interpreted from inside recompiled code, and instead of it.
    #[cfg(test)]
    interpreted: (AtomicU64, AtomicU64),
}

// SAFETY: `table` points into the mapping `code` owns; its entries are atomic.
unsafe impl Send for Jit {}
// SAFETY: as above; everything else is behind locks or atomic.
unsafe impl Sync for Jit {}

// SAFETY: `enter` points into the mapping the same value owns.
unsafe impl Send for Code {}

/// The part of the recompiler that changes.
struct Code {
    compiler: Compiler,
    workspace: Workspace,
    background: Option<Background>,
    /// Regions of earlier runs, and how many of them were used.
    saved: Option<Arc<Saved>>,
    taken: u64,
    code: HostRange,
    used: usize,
    table: Arc<HostRange>,
    /// See [`Enter`]; null if it could not be made.
    enter: *mut u8,
    /// Addresses whose region could not be compiled.
    rejected: HashSet<u32>,
    pub regions: u64,
    flushes: u64,
    compile_time: Duration,
    pub instructions: u64,
    /// Addresses of all instructions compiled.
    inside: FastSet<u32>,
}

/// Turns guest code into host code; the result does not depend on where it is put.
#[derive(Clone)]
struct Compiler {
    memory: FlatMemory,
    isa: OwnedTargetIsa,
    /// Host address of the entry table.
    table: i64,
    has_fma: bool,
}

struct Workspace {
    context: cranelift_codegen::Context,
    builder: FunctionBuilderContext,
}

impl Workspace {
    fn new() -> Self {
        Self {
            context: cranelift_codegen::Context::new(),
            builder: FunctionBuilderContext::new(),
        }
    }
}

struct Compiled {
    host_code: Vec<u8>,
    /// Address and instruction: the region's own ones, then those of copied functions.
    code: Vec<(u32, u32)>,
    /// How many are the region's own.
    own: usize,
    /// See [`Region::entries`].
    entries: Vec<u32>,
}

impl Compiled {
    /// Whether the guest still has the instructions this was made from.
    fn is_current(&self, fetch: impl Fn(u32) -> Option<u32>) -> bool {
        let mut code = self.code.iter();
        code.all(|(pc, instruction)| fetch(*pc) == Some(*instruction))
    }
}

impl Compiler {
    /// Names everything but the guest's instructions that host code depends on.
    fn key(&self) -> Option<u64> {
        let program = std::fs::read("/proc/self/exe").ok()?;
        let processor: Vec<String> = self
            .isa
            .isa_flags()
            .iter()
            .map(|flag| flag.to_string())
            .collect();
        let parts = [
            content_hash(&program),
            content_hash(processor.join(" ").as_bytes()),
            self.has_fma.into(),
            self.table as u64,
        ];
        Some(content_hash(parts.map(u64::to_le_bytes).as_flattened()))
    }

    /// `table`: the entry table, for what is compiled already.
    fn compile(
        &self,
        entry: u32,
        table: &HostRange,
        workspace: &mut Workspace,
    ) -> Option<Compiled> {
        let known = |pc| !table.entry(pc).is_null();
        let region = Region::scan(entry, |pc| self.memory.fetch(pc), known)?;
        workspace.context.func =
            Function::with_name_signature(UserFuncName::default(), region_signature());
        let builder = FunctionBuilder::new(&mut workspace.context.func, &mut workspace.builder);
        Translator::new(builder, &region, self.table, self.has_fma).translate();
        let host_code = self.generate(workspace)?;
        let own = region.code.len();
        let copied = region.leaves.into_values().flatten();
        Some(Compiled {
            host_code,
            code: region.code.into_iter().chain(copied).collect(),
            own,
            entries: region.entries,
        })
    }

    /// Host code for the function in the workspace.
    ///
    /// Regions are written with the `tail` convention, the only one that officially has tail calls.
    /// But that one makes every region save six host registers and restore them again. Only
    /// `enter` needs them kept, so regions are compiled with the convention that keeps none.
    fn generate(&self, workspace: &mut Workspace) -> Option<Vec<u8>> {
        let function = &mut workspace.context.func;
        if cfg!(debug_assertions)
            && let Err(errors) = cranelift_codegen::verify_function(function, &*self.isa)
        {
            panic!("{errors}");
        }
        let stencil = &mut function.stencil;
        let signatures = stencil.dfg.signatures.values_mut();
        for signature in signatures.chain([&mut stencil.signature]) {
            if signature.call_conv == CallConv::Tail {
                signature.call_conv = CallConv::Winch;
            }
        }
        let result = workspace
            .context
            .compile(&*self.isa, &mut ControlPlane::default());
        let bytes = match result {
            Ok(compiled) if compiled.buffer.relocs().is_empty() => {
                Some(compiled.code_buffer().to_vec())
            }
            Ok(_) => None,
            Err(error) => {
                eprintln!("jit: {:?}", error.inner);
                None
            }
        };
        workspace.context.clear();
        bytes
    }
}

struct Finished {
    generation: u64,
    entry: u32,
    compiled: Option<Compiled>,
    /// Another region with this entry was ready first.
    covered: bool,
    time: Duration,
}

/// Threads that compile while the guest keeps running in the interpreter.
struct Background {
    jobs: mpsc::Sender<(u64, u32)>,
    finished: mpsc::Receiver<Finished>,
    /// Counts flushes: work for an earlier generation is dropped.
    generation: u64,
    pending: HashSet<u32>,
    visits: HashMap<u32, u32>,
}

impl Background {
    fn start(compiler: &Compiler, table: &Arc<HostRange>, saved: Option<Arc<Saved>>) -> Self {
        let (jobs, queue) = mpsc::channel::<(u64, u32)>();
        let (results, finished) = mpsc::channel();
        let queue = Arc::new(Mutex::new(queue));
        let threads = std::thread::available_parallelism().map_or(1, |count| count.get() / 2);
        for index in 0..threads.clamp(1, 6) {
            let (compiler, table) = (compiler.clone(), Arc::clone(table));
            let saved = saved.clone();
            let (queue, results) = (Arc::clone(&queue), results.clone());
            let work = move || {
                let mut workspace = Workspace::new();
                loop {
                    let job = queue.lock().expect("a compiler thread panicked").recv();
                    // The recompiler is gone.
                    let Ok((generation, entry)) = job else { return };
                    let started = Instant::now();
                    let covered = !table.entry(entry).is_null();
                    let compiled = (!covered)
                        .then(|| compiler.compile(entry, &table, &mut workspace))
                        .flatten();
                    if let (Some(saved), Some(compiled)) = (&saved, &compiled) {
                        saved.add(entry, compiled);
                    }
                    let finished = Finished {
                        generation,
                        entry,
                        compiled,
                        covered,
                        time: started.elapsed(),
                    };
                    if results.send(finished).is_err() {
                        return;
                    }
                }
            };
            let _ = std::thread::Builder::new()
                .name(format!("jit-{index}"))
                .spawn(work);
        }
        Self {
            jobs,
            finished,
            generation: 0,
            pending: HashSet::new(),
            visits: HashMap::new(),
        }
    }

    /// Notes that execution reached code that is not compiled.
    fn visit(&mut self, pc: u32, threshold: u32) {
        let visits = self.visits.entry(pc).or_default();
        *visits += 1;
        if *visits >= threshold && self.pending.insert(pc) {
            let _ = self.jobs.send((self.generation, pc));
        }
    }
}

fn region_signature() -> Signature {
    let mut signature = Signature::new(CallConv::Tail);
    for ty in [
        types::I64,
        types::I64,
        types::I64,
        types::I64,
        types::I64,
        types::I32,
    ] {
        signature.params.push(AbiParam::new(ty));
    }
    signature.returns.push(AbiParam::new(types::I64));
    signature
}

impl Jit {
    /// `None` when the host is not supported.
    pub fn new(arena: Arc<GuestArena>) -> Option<Self> {
        if !cfg!(all(target_arch = "x86_64", target_os = "linux")) {
            return None;
        }
        let mut flags = settings::builder();
        flags.set("opt_level", "speed").ok()?;
        // Tail calls need them.
        flags.set("preserve_frame_pointers", "true").ok()?;
        // See `generate`.
        flags.set("enable_verifier", "false").ok()?;
        let isa = cranelift_native::builder()
            .ok()?
            .finish(settings::Flags::new(flags))
            .ok()?;
        #[cfg(target_arch = "x86_64")]
        let (has_fma, usable) = (
            std::is_x86_feature_detected!("fma"),
            std::is_x86_feature_detected!("sse4.2") && std::is_x86_feature_detected!("ssse3"),
        );
        #[cfg(not(target_arch = "x86_64"))]
        let (has_fma, usable) = (false, false);
        if !usable {
            return None;
        }
        let read_write = libc::PROT_READ | libc::PROT_WRITE;
        let table = Arc::new(HostRange::at(TABLE_ADDRESS as _, TABLE_SIZE, read_write)?);
        let mut code = Code {
            compiler: Compiler {
                memory: FlatMemory::new(arena),
                isa,
                table: table.base.as_ptr() as i64,
                has_fma,
            },
            workspace: Workspace::new(),
            background: None,
            saved: None,
            taken: 0,
            code: HostRange::new(CODE_SIZE, read_write | libc::PROT_EXEC)?,
            used: 0,
            table,
            enter: std::ptr::null_mut(),
            rejected: HashSet::new(),
            regions: 0,
            flushes: 0,
            compile_time: Duration::ZERO,
            instructions: 0,
            inside: FastSet::default(),
        };
        code.build_enter()?;
        Some(Self {
            memory: code.compiler.memory.clone(),
            table: code.table.base.as_ptr().cast(),
            enter: AtomicPtr::new(code.enter),
            full: AtomicBool::new(false),
            executing: RwLock::new(()),
            code: Mutex::new(code),
            #[cfg(test)]
            interpreted: Default::default(),
        })
    }

    /// Compiles on other threads, and only code that runs repeatedly. With `files`, a path
    /// without extension, what is compiled is kept there for the next run.
    pub fn in_background(self, files: Option<&Path>) -> Self {
        {
            let mut code = self.code();
            code.saved = files
                .and_then(|path| Saved::open(path, code.compiler.key()?))
                .map(Arc::new);
            let saved = code.saved.clone();
            code.background = Some(Background::start(&code.compiler, &code.table, saved));
        }
        self
    }

    fn code(&self) -> std::sync::MutexGuard<'_, Code> {
        self.code.lock().expect("the recompiler panicked")
    }

    pub fn arena(&self) -> &Arc<GuestArena> {
        self.memory.arena()
    }

    fn entry(&self, pc: u32) -> *const u8 {
        // SAFETY: pc / 4 < 2^30, so the entry is inside the table.
        unsafe { &*self.table.add((pc >> 2) as usize) }.load(Ordering::Acquire)
    }

    /// Drops all recompiled code, once no thread runs it any more.
    fn flush(&self) {
        let _alone = self.executing.write().expect("recompiled code panicked");
        let mut code = self.code();
        // Another thread may have been here first.
        if self.arena().take_code_dirty() | self.full.swap(false, Ordering::AcqRel) {
            code.flush();
            self.enter.store(code.enter, Ordering::Release);
        }
    }

    /// Finds or makes the code for `pc`. `None` if there is none (yet).
    fn prepare(&self, pc: u32, threshold: u32) -> Option<*const u8> {
        let mut code = self.code();
        code.collect();
        let entry = self.entry(pc);
        if !entry.is_null() {
            return Some(entry);
        }
        if code.is_full() {
            self.full.store(true, Ordering::Release);
            return None;
        }
        if pc & 3 != 0 || code.rejected.contains(&pc) {
            return None;
        }
        if let Some(saved) = &code.saved {
            let memory = &code.compiler.memory;
            if let Some(compiled) = saved.find(pc, |pc| memory.fetch(pc)) {
                code.taken += 1;
                code.install(pc, &compiled)?;
                return Some(self.entry(pc));
            }
        }
        let inside = code.inside.contains(&pc);
        if let Some(background) = &mut code.background {
            let factor = if inside { VISITS_INSIDE } else { 1 };
            background.visit(pc, threshold * factor);
            return None;
        }
        let code = &mut *code;
        let started = Instant::now();
        let compiled = code.compiler.compile(pc, &code.table, &mut code.workspace);
        code.compile_time += started.elapsed();
        if compiled
            .and_then(|compiled| code.install(pc, &compiled))
            .is_none()
        {
            code.rejected.insert(pc);
            return None;
        }
        Some(self.entry(pc))
    }

    /// Runs recompiled code from `state.pc` until the budget is used up, code is missing or
    /// `run.step` asks to stop. Returns the remaining budget, or `None` if nothing can run here.
    ///
    /// `threshold`: how often code must be reached before background compilation takes it.
    ///
    /// # Safety
    /// `state` and everything `run.context` refers to must stay valid and unaliased for the call,
    /// and `run.step` must accept this `run`.
    pub unsafe fn run(
        &self,
        state: *mut PpcState,
        run: *mut JitRun,
        budget: i64,
        threshold: u32,
    ) -> Option<i64> {
        if self.arena().code_dirty() || self.full.load(Ordering::Acquire) {
            self.flush();
        }
        let _running = self.executing.read().expect("recompiled code panicked");
        let enter = self.enter.load(Ordering::Acquire);
        if enter.is_null() {
            return None;
        }
        // SAFETY: valid per the contract of this function.
        let pc = unsafe { (*state).pc };
        let mut entry = self.entry(pc);
        if entry.is_null() {
            entry = self.prepare(pc, threshold)?;
        }
        // SAFETY: `enter` was generated with this signature, `entry` for this arena, and both stay
        // while `_running` is held; the pointers are valid per the contract.
        Some(unsafe {
            std::mem::transmute::<*mut u8, Enter>(enter)(
                state,
                run,
                self.memory.arena().memory_base(),
                self.memory.arena().page_table(),
                budget,
                pc,
                entry,
            )
        })
    }
}

impl Code {
    /// The host-convention function that calls a region.
    fn build_enter(&mut self) -> Option<()> {
        let mut signature = Signature::new(CallConv::SystemV);
        signature.params = region_signature().params;
        signature.params.push(AbiParam::new(types::I64));
        signature.returns.push(AbiParam::new(types::I64));
        let workspace = &mut self.workspace;
        workspace.context.func = Function::with_name_signature(UserFuncName::default(), signature);
        let mut b = FunctionBuilder::new(&mut workspace.context.func, &mut workspace.builder);
        let block = b.create_block();
        b.append_block_params_for_function_params(block);
        b.switch_to_block(block);
        let params = b.block_params(block).to_vec();
        let region = b.import_signature(region_signature());
        let mut arguments = params[..6].to_vec();
        arguments[0] = b.ins().iadd_imm(params[0], i64::from(STATE_ORIGIN));
        let call = b.ins().call_indirect(region, params[6], &arguments);
        let result = b.inst_results(call)[0];
        b.ins().return_(&[result]);
        b.seal_all_blocks();
        b.finalize();
        let host_code = self.compiler.generate(&mut self.workspace)?;
        let address = self.emit(&host_code)?;
        self.enter = address.cast_mut();
        Some(())
    }

    /// Copies host code into executable memory.
    fn emit(&mut self, bytes: &[u8]) -> Option<*const u8> {
        let start = self.used.next_multiple_of(32);
        if start + bytes.len() > CODE_SIZE {
            return None;
        }
        // SAFETY: in bounds of the code mapping; nothing executes the fresh range yet.
        let address = unsafe {
            let target = self.code.base.as_ptr().add(start);
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
            target
        };
        self.used = start + bytes.len();
        Some(address)
    }

    /// Drops all recompiled code. Must not be called while it runs.
    pub fn flush(&mut self) {
        self.flushes += 1;
        self.report("flush");
        self.table.discard();
        self.compiler.memory.arena().clear_compiled();
        if let Some(background) = &mut self.background {
            background.generation += 1;
            background.pending.clear();
        }
        self.rejected.clear();
        self.inside.clear();
        self.used = 0;
        self.enter = std::ptr::null_mut();
        self.build_enter();
    }

    /// `XENIA_JIT_STATS=1`: a line per flush and per 1000 regions.
    fn report(&self, event: &str) {
        if stats_wanted() {
            eprintln!(
                "jit: {event}: {} regions, {} instructions ({} distinct), {} from earlier runs, {} bytes, {:.1} s compiling, {} flushes, {} interpreted, {} cold",
                self.regions,
                self.instructions,
                self.inside.len(),
                self.taken,
                self.used,
                self.compile_time.as_secs_f32(),
                self.flushes,
                INTERPRETED
                    .iter()
                    .map(|count| count.load(Ordering::Relaxed))
                    .sum::<u64>(),
                COLD.load(Ordering::Relaxed),
            );
            let mut top: Vec<_> = INTERPRETED
                .iter()
                .map(|count| count.load(Ordering::Relaxed))
                .enumerate()
                .collect();
            top.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
            for (key, count) in top.into_iter().take(12).filter(|(_, count)| *count > 0) {
                eprintln!(
                    "jit:   opcode {} extended {} x{count}",
                    key >> 11,
                    key & 0x7FF
                );
            }
            let places = INTERPRETED_AT.lock().expect("statistics poisoned");
            let mut top: Vec<_> = places.iter().collect();
            top.sort_by_key(|(_, (count, _))| std::cmp::Reverse(*count));
            for (pc, (count, instruction)) in top.into_iter().take(12) {
                eprintln!("jit:   at 0x{pc:08X}: {instruction:08X} x{count}");
            }
        }
    }

    fn is_full(&self) -> bool {
        self.used + (4 << 20) > CODE_SIZE
    }

    /// Takes over what the compiler threads have finished.
    fn collect(&mut self) {
        loop {
            let Some(background) = &mut self.background else {
                return;
            };
            if background.pending.is_empty() {
                return;
            }
            let Ok(finished) = background.finished.try_recv() else {
                return;
            };
            self.compile_time += finished.time;
            if finished.generation != background.generation {
                continue;
            }
            background.pending.remove(&finished.entry);
            background.visits.remove(&finished.entry);
            if finished.covered {
                continue;
            }
            let Some(compiled) = finished.compiled else {
                self.rejected.insert(finished.entry);
                continue;
            };
            if self.is_full() {
                return;
            }
            // The guest may have changed the code meanwhile.
            let memory = &self.compiler.memory;
            if compiled.is_current(|pc| memory.fetch(pc))
                && self.install(finished.entry, &compiled).is_none()
            {
                self.rejected.insert(finished.entry);
            }
        }
    }

    fn install(&mut self, entry: u32, compiled: &Compiled) -> Option<()> {
        let address = self.emit(&compiled.host_code)?;
        write_map(address, compiled.host_code.len(), entry);
        for page in compiled
            .code
            .iter()
            .map(|(pc, _)| pc & !0xFFF)
            .collect::<BTreeSet<_>>()
        {
            self.compiler.memory.arena().mark_compiled(page);
        }
        for pc in &compiled.entries {
            if *pc != entry && !self.table.entry(*pc).is_null() {
                continue;
            }
            // SAFETY: inside the table, as in `entry`.
            unsafe {
                self.table
                    .base
                    .as_ptr()
                    .cast::<*const u8>()
                    .add((pc >> 2) as usize)
                    .write(address);
            }
        }
        self.regions += 1;
        self.instructions += compiled.own as u64;
        let own = &compiled.code[..compiled.own];
        self.inside.extend(own.iter().map(|(pc, _)| pc));
        if self.regions % 1000 == 0 {
            self.report("progress");
        }
        Some(())
    }
}

/// Appends a region to the file named by `XENIA_JIT_MAP`, in the format of a perf map, so that a
/// sampled host address can be traced back to guest code.
fn write_map(address: *const u8, size: usize, entry: u32) {
    use std::io::Write;
    static MAP: std::sync::OnceLock<Option<std::sync::Mutex<std::fs::File>>> =
        std::sync::OnceLock::new();
    let map = MAP.get_or_init(|| {
        let file = std::fs::File::create(std::env::var_os("XENIA_JIT_MAP")?).ok()?;
        Some(std::sync::Mutex::new(file))
    });
    if let Some(map) = map {
        let mut file = map.lock().expect("map poisoned");
        // A diagnostic aid: a full disk must not stop the emulation.
        let _ = writeln!(file, "{:x} {size:x} {entry:08X}", address as usize);
    }
}

/// How an instruction ends a basic block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flow {
    Next,
    /// Direct branch; `bool` = conditional.
    Branch(u32, bool),
    /// Direct call.
    Call(u32, bool),
    /// bclr/bcctr.
    Indirect(bool),
    /// Always handled by the interpreter, which changes the pc.
    Leave,
}

fn flow(pc: u32, instruction: u32) -> Flow {
    let unconditional = (instruction >> 21) & 0x14 == 0x14;
    let link = instruction & 1 != 0;
    match instruction >> 26 {
        16 => {
            let offset = i32::from((instruction & 0xFFFC) as u16 as i16) as u32;
            let target = if instruction & 2 != 0 {
                offset
            } else {
                pc.wrapping_add(offset)
            };
            if link {
                Flow::Call(target, !unconditional)
            } else {
                Flow::Branch(target, !unconditional)
            }
        }
        17 => Flow::Leave,
        18 => {
            let offset = (((instruction & 0x03FF_FFFC) << 6) as i32 >> 6) as u32;
            let target = if instruction & 2 != 0 {
                offset
            } else {
                pc.wrapping_add(offset)
            };
            if link {
                Flow::Call(target, false)
            } else {
                Flow::Branch(target, false)
            }
        }
        19 => match (instruction >> 1) & 0x3FF {
            16 | 528 => Flow::Indirect(!unconditional),
            18 | 274 => Flow::Leave,
            _ => Flow::Next,
        },
        _ => Flow::Next,
    }
}

/// The function at `start` if it is short and runs straight to its return, which leads back to
/// the caller.
fn leaf(start: u32, fetch: impl Fn(u32) -> Option<u32>) -> Option<Vec<(u32, u32)>> {
    let mut code = Vec::new();
    for index in 0..LEAF_LIMIT {
        let pc = start.wrapping_add(index * 4);
        let instruction = fetch(pc)?;
        code.push((pc, instruction));
        if instruction == RETURN {
            return Some(code);
        }
        let sets_link = instruction & 0xFC1F_FFFE == 0x7C08_03A6;
        if sets_link || flow(pc, instruction) != Flow::Next {
            return None;
        }
    }
    None
}

/// The condition register fields an instruction reads, and those it replaces entirely, as bit
/// masks. Replacing may go unmentioned; reading may not.
fn condition_fields(instruction: u32) -> (u8, u8) {
    let compared = 1 << ((instruction >> 23) & 7);
    let extended = (instruction >> 1) & 0x3FF;
    let tested = if (instruction >> 21) & 0x10 == 0 {
        1 << ((instruction >> 18) & 7)
    } else {
        0
    };
    match (instruction >> 26, extended) {
        (10 | 11, _) | (31 | 63, 0 | 32) => (0, compared),
        (13 | 28 | 29, _) => (0, 1),
        (16, _) | (19, 16 | 528) => (tested, 0),
        (17 | 19, _) | (31, 19 | 512) => (0xFF, 0),
        _ => (0, 0),
    }
}

struct Region {
    /// Instructions by address.
    code: BTreeMap<u32, u32>,
    /// Functions copied into the region, by the address of the call.
    leaves: BTreeMap<u32, Vec<(u32, u32)>>,
    leaders: BTreeSet<u32>,
    /// Targets of backward branches.
    loops: BTreeSet<u32>,
    /// Addresses the region may be entered at: its start, every return address, and where
    /// branches meet.
    entries: Vec<u32>,
    /// Leaders that only one place in the region leads to.
    single_way: BTreeSet<u32>,
    /// By leader, the condition register fields that may be read before they are replaced.
    conditions: BTreeMap<u32, u8>,
}

impl Region {
    /// As [`flow`], but calls of copied functions end no block.
    fn flow(&self, pc: u32, instruction: u32) -> Flow {
        if self.leaves.contains_key(&pc) {
            Flow::Next
        } else {
            flow(pc, instruction)
        }
    }

    /// Follows the code from `entry` on. It ends where code is `known`: what can be entered assumes
    /// nothing about registers, so going there costs a jump only, and nothing is compiled twice.
    fn scan(
        entry: u32,
        fetch: impl Fn(u32) -> Option<u32>,
        known: impl Fn(u32) -> bool,
    ) -> Option<Self> {
        let mut region = Self {
            code: BTreeMap::new(),
            leaves: BTreeMap::new(),
            leaders: BTreeSet::from([entry]),
            loops: BTreeSet::new(),
            entries: vec![entry],
            single_way: BTreeSet::new(),
            conditions: BTreeMap::new(),
        };
        let mut pending = std::collections::VecDeque::from([entry]);
        while let Some(start) = pending.pop_front() {
            let mut pc = start;
            while !region.code.contains_key(&pc) && region.code.len() < REGION_LIMIT {
                if pc != entry && known(pc) {
                    break;
                }
                let Some(instruction) = fetch(pc) else { break };
                region.code.insert(pc, instruction);
                let next = pc.wrapping_add(4);
                let mut flow = flow(pc, instruction);
                if let Flow::Call(target, false) = flow
                    && let Some(leaf) = leaf(target, &fetch)
                {
                    region.leaves.insert(pc, leaf);
                    flow = Flow::Next;
                }
                if let Flow::Branch(target, _) = flow {
                    region.leaders.insert(target);
                    if target <= pc {
                        region.loops.insert(target);
                    }
                    pending.push_back(target);
                }
                match flow {
                    Flow::Next => {}
                    Flow::Branch(_, conditional) => {
                        region.leaders.insert(next);
                        if !conditional {
                            break;
                        }
                    }
                    Flow::Call(..) | Flow::Leave => {
                        region.leaders.insert(next);
                        region.entries.push(next);
                    }
                    Flow::Indirect(conditional) => {
                        region.leaders.insert(next);
                        if instruction & 1 != 0 {
                            region.entries.push(next);
                        } else if !conditional {
                            break;
                        }
                    }
                }
                pc = next;
            }
        }
        if !region.code.contains_key(&entry) {
            return None;
        }
        let code = &region.code;
        region.leaders.retain(|pc| code.contains_key(pc));
        region.entries.retain(|pc| code.contains_key(pc));
        region.entries.sort_unstable();
        region.entries.dedup();
        let mut ways = BTreeMap::<u32, u32>::new();
        for pc in &region.entries {
            *ways.entry(*pc).or_default() += 2;
        }
        for (pc, instruction) in &region.code {
            let (target, falls_through) = match region.flow(*pc, *instruction) {
                Flow::Next => (None, true),
                Flow::Branch(target, conditional) | Flow::Call(target, conditional) => {
                    (Some(target), conditional)
                }
                Flow::Indirect(conditional) => (None, conditional),
                Flow::Leave => (None, false),
            };
            let next = falls_through.then_some(pc.wrapping_add(4));
            for pc in target.into_iter().chain(next) {
                *ways.entry(pc).or_default() += 1;
            }
        }
        region.single_way = region
            .leaders
            .iter()
            .copied()
            .filter(|pc| ways.get(pc) == Some(&1))
            .collect();
        // Where several ways meet, blocks assume nothing about registers. Entering there costs
        // nothing, and spares a region of its own when a thread is resumed inside a loop, or
        // comes from the interpreter.
        region.entries = region
            .leaders
            .difference(&region.single_way)
            .copied()
            .collect();
        region.find_conditions();
        Some(region)
    }

    /// The instructions of the basic block at `leader`, with those of copied functions, and the
    /// address after it.
    fn block(&self, leader: u32) -> (Vec<(u32, u32)>, u32) {
        let mut block = Vec::new();
        let mut next = leader;
        while let Some(instruction) = self.code.get(&next) {
            let pc = next;
            block.push((pc, *instruction));
            block.extend(self.leaves.get(&pc).into_iter().flatten());
            next = pc.wrapping_add(4);
            if self.flow(pc, *instruction) != Flow::Next || self.leaders.contains(&next) {
                break;
            }
        }
        (block, next)
    }

    /// The condition register fields that may be read after a block that ends with `last`,
    /// before they are replaced. Outside the region anything may be.
    fn conditions_after(&self, (pc, instruction): (u32, u32), next: u32) -> u8 {
        let at = |pc: u32| self.conditions.get(&pc).copied().unwrap_or(0xFF);
        match self.flow(pc, instruction) {
            Flow::Next => at(next),
            Flow::Branch(target, false) => at(target),
            Flow::Branch(target, true) => at(target) | at(next),
            Flow::Call(..) | Flow::Indirect(_) | Flow::Leave => 0xFF,
        }
    }

    fn find_conditions(&mut self) {
        // By block: the last instruction, the address after it, the fields read and replaced.
        let mut blocks = Vec::new();
        for leader in &self.leaders {
            let (block, next) = self.block(*leader);
            let (mut read, mut replaced) = (0, 0);
            for (_, instruction) in &block {
                let (reads, replaces) = condition_fields(*instruction);
                read |= reads & !replaced;
                replaced |= replaces;
            }
            // The last one of the region's own code: a copied function may follow it.
            let last = next.wrapping_sub(4);
            blocks.push((*leader, (last, self.code[&last]), next, read, replaced));
            self.conditions.insert(*leader, read);
        }
        let mut changed = true;
        while changed {
            changed = false;
            for (leader, last, next, read, replaced) in blocks.iter().rev() {
                let before = read | self.conditions_after(*last, *next) & !replaced;
                changed |= self.conditions.insert(*leader, before) != Some(before);
            }
        }
    }
}

/// A condition register field as known inside a block.
#[derive(Clone, Copy)]
enum Condition {
    Byte(Value),
    Integer { signed: bool, a: Value, b: Value },
    Float { a: Value, b: Value },
}

/// A vector register: the guest byte order, and/or four native 32-bit lanes.
#[derive(Clone, Copy, Default)]
struct Vector {
    raw: Option<Value>,
    words: Option<Value>,
}

/// Register contents known inside the current block; `*_dirty` ones are not in memory yet.
#[derive(Clone)]
struct Cache {
    gpr: [Option<Value>; 32],
    gpr_dirty: u32,
    fpr: [Option<Value>; 32],
    fpr_dirty: u32,
    vr: [Vector; 128],
    vr_dirty: u128,
    cr: [Option<Condition>; 8],
    cr_dirty: u8,
    xer: Option<Value>,
    ctr: Option<Value>,
    lr: Option<Value>,
    /// Addresses (register value, displacement, for writing) whose pages were found accessible.
    checked: Vec<(Value, i64, bool)>,
}

impl Cache {
    /// Whether an access close to an earlier one with the same base needs no check of its own.
    /// Structures do not straddle ordinary memory and registers, and memory is only unmapped by
    /// system calls, which end a block.
    fn is_checked(&self, (base, displacement): (Value, i64), write: bool) -> bool {
        self.checked.iter().any(|(known, at, for_writing)| {
            *known == base
                && (*for_writing || !write)
                && (displacement - at).unsigned_abs() < 0x1000
        })
    }
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            gpr: [None; 32],
            gpr_dirty: 0,
            fpr: [None; 32],
            fpr_dirty: 0,
            vr: [Vector::default(); 128],
            vr_dirty: 0,
            cr: [None; 8],
            cr_dirty: 0,
            xer: None,
            ctr: None,
            lr: None,
            checked: Vec::new(),
        }
    }
}

struct Translator<'a> {
    b: FunctionBuilder<'a>,
    region: &'a Region,
    blocks: BTreeMap<u32, Block>,
    table: i64,
    has_fma: bool,
    region_signature: SigRef,
    step_signature: SigRef,
    state: Value,
    run: Value,
    memory: Value,
    pages: Value,
    budget: cranelift_frontend::Variable,
    cache: Cache,
    /// Caches (clean) at the end of the only way into a block still to be translated.
    inherited: BTreeMap<u32, Cache>,
    /// Base and displacement of the address the next memory access uses.
    origin: Option<(Value, i64)>,
    pc: u32,
    /// What was converted to the 64-bit integers in these floating-point registers.
    rounded: HashMap<Value, Value>,
    /// Instructions of the block after the current one.
    rest: i64,
    /// Condition register fields that matter after the current block. The others need not be
    /// written back at its end.
    conditions_after: u8,
    host: MemFlags,
    guest: MemFlags,
}

const SWAP_WORDS: [u8; 16] = [3, 2, 1, 0, 7, 6, 5, 4, 11, 10, 9, 8, 15, 14, 13, 12];

impl<'a> Translator<'a> {
    fn new(mut b: FunctionBuilder<'a>, region: &'a Region, table: i64, has_fma: bool) -> Self {
        let region_signature = b.import_signature(region_signature());
        let mut step = Signature::new(CallConv::SystemV);
        step.params = vec![
            AbiParam::new(types::I64),
            AbiParam::new(types::I32),
            AbiParam::new(types::I64),
        ];
        step.returns = vec![AbiParam::new(types::I32)];
        let step_signature = b.import_signature(step);
        let budget = cranelift_frontend::Variable::from_u32(0);
        b.declare_var(budget, types::I64);
        let mut host = MemFlags::trusted();
        host.set_alias_region(Some(AliasRegion::Vmctx));
        let mut guest = MemFlags::new().with_notrap();
        guest.set_alias_region(Some(AliasRegion::Heap));
        let start = b.create_block();
        b.append_block_params_for_function_params(start);
        b.switch_to_block(start);
        let params = b.block_params(start).to_vec();
        b.def_var(budget, params[4]);
        let blocks: BTreeMap<u32, Block> = region
            .leaders
            .iter()
            .map(|pc| (*pc, b.create_block()))
            .collect();
        let mut this = Self {
            b,
            region,
            blocks,
            table,
            has_fma,
            region_signature,
            step_signature,
            state: params[0],
            run: params[1],
            memory: params[2],
            pages: params[3],
            budget,
            cache: Cache::default(),
            inherited: BTreeMap::new(),
            origin: None,
            pc: 0,
            rounded: HashMap::new(),
            rest: 0,
            conditions_after: 0xFF,
            host,
            guest,
        };
        // Leave at once without budget, else go to the requested entry.
        let body = this.b.create_block();
        let stop = this.b.create_block();
        this.b.set_cold_block(stop);
        let enough = this
            .b
            .ins()
            .icmp_imm(IntCC::SignedGreaterThan, params[4], 0);
        this.b.ins().brif(enough, body, &[], stop, &[]);
        this.b.switch_to_block(stop);
        this.b.ins().store(
            this.host,
            params[5],
            this.state,
            offset_of!(PpcState, pc) as i32 - STATE_ORIGIN,
        );
        this.b.ins().return_(&[params[4]]);
        this.b.switch_to_block(body);
        if let [only] = region.entries[..] {
            let target = this.blocks[&only];
            this.b.ins().jump(target, &[]);
        } else {
            let mut switch = Switch::new();
            for pc in &region.entries {
                switch.set_entry(u128::from(*pc), this.blocks[pc]);
            }
            let first = this.blocks[&region.entries[0]];
            switch.emit(&mut this.b, params[5], first);
        }
        this
    }

    fn translate(mut self) {
        let leaders: Vec<u32> = self.region.leaders.iter().copied().collect();
        for leader in leaders {
            self.b.switch_to_block(self.blocks[&leader]);
            self.cache = self.inherited.remove(&leader).unwrap_or_default();
            let region = self.region;
            let (block, next) = region.block(leader);
            let last = next.wrapping_sub(4);
            self.conditions_after = region.conditions_after((last, region.code[&last]), next);
            // For the instruction budget.
            let count = block.len() as i64;
            let budget = self.b.use_var(self.budget);
            if self.region.loops.contains(&leader) {
                let body = self.b.create_block();
                let stop = self.b.create_block();
                self.b.set_cold_block(stop);
                let enough = self.b.ins().icmp_imm(IntCC::SignedGreaterThan, budget, 0);
                self.b.ins().brif(enough, body, &[], stop, &[]);
                self.b.switch_to_block(stop);
                self.leave_at(leader, budget);
                self.b.switch_to_block(body);
            }
            let left = self.b.ins().iadd_imm(budget, -count);
            self.b.def_var(self.budget, left);
            let mut ended = false;
            let mut in_leaf = false;
            for (rest, (pc, instruction)) in (0..count).rev().zip(block) {
                self.pc = pc;
                self.rest = rest;
                if in_leaf && instruction == RETURN {
                    in_leaf = false;
                } else if !in_leaf && region.leaves.contains_key(&pc) {
                    in_leaf = true;
                    let link = i64::from(pc.wrapping_add(4));
                    let link = self.b.ins().iconst(types::I64, link);
                    self.set_lr(link);
                } else {
                    ended = self.instruction(instruction);
                }
            }
            if !ended {
                self.cache.cr_dirty &= self.conditions_after;
                self.flush();
                self.go(next);
            }
        }
        self.b.seal_all_blocks();
        self.b.finalize();
    }

    // --- state access -------------------------------------------------------------------------

    /// Cranelift wants narrow constants zero-extended.
    fn constant(&mut self, ty: Type, value: i64) -> Value {
        let value = if ty == types::I32 {
            i64::from(value as u32)
        } else {
            value
        };
        self.b.ins().iconst(ty, value)
    }

    fn load_state(&mut self, ty: Type, offset: usize) -> Value {
        let offset = offset as i32 - STATE_ORIGIN;
        self.b.ins().load(ty, self.host, self.state, offset)
    }

    fn store_state(&mut self, value: Value, offset: usize) {
        let offset = offset as i32 - STATE_ORIGIN;
        self.b.ins().store(self.host, value, self.state, offset);
    }

    fn gpr_offset(register: usize) -> usize {
        offset_of!(PpcState, gpr) + register * 8
    }

    fn fpr_offset(register: usize) -> usize {
        offset_of!(PpcState, fpr) + register * 8
    }

    fn vr_offset(register: usize) -> usize {
        offset_of!(PpcState, vr) + register * 16
    }

    fn gpr(&mut self, register: usize) -> Value {
        if let Some(value) = self.cache.gpr[register] {
            return value;
        }
        let value = self.load_state(types::I64, Self::gpr_offset(register));
        self.cache.gpr[register] = Some(value);
        value
    }

    fn gpr32(&mut self, register: usize) -> Value {
        let value = self.gpr(register);
        self.b.ins().ireduce(types::I32, value)
    }

    /// The register, or zero for r0 (the RA|0 operand form).
    fn gpr_or_zero(&mut self, register: usize) -> Value {
        if register == 0 {
            self.b.ins().iconst(types::I64, 0)
        } else {
            self.gpr(register)
        }
    }

    fn set_gpr(&mut self, register: usize, value: Value) {
        self.cache.gpr[register] = Some(value);
        self.cache.gpr_dirty |= 1 << register;
    }

    fn fpr(&mut self, register: usize) -> Value {
        if let Some(value) = self.cache.fpr[register] {
            return value;
        }
        let value = self.load_state(types::F64, Self::fpr_offset(register));
        self.cache.fpr[register] = Some(value);
        value
    }

    fn set_fpr(&mut self, register: usize, value: Value) {
        self.cache.fpr[register] = Some(value);
        self.cache.fpr_dirty |= 1 << register;
    }

    fn little(&self) -> MemFlags {
        MemFlags::new().with_endianness(Endianness::Little)
    }

    fn cast(&mut self, ty: Type, value: Value) -> Value {
        if self.b.func.dfg.value_type(value) == ty {
            return value;
        }
        let flags = self.little();
        self.b.ins().bitcast(ty, flags, value)
    }

    fn shuffle(&mut self, a: Value, b: Value, lanes: [u8; 16]) -> Value {
        let mask = self.b.func.dfg.immediates.push(lanes.to_vec().into());
        self.b.ins().shuffle(a, b, mask)
    }

    fn swap_words(&mut self, value: Value) -> Value {
        let bytes = self.cast(types::I8X16, value);
        self.shuffle(bytes, bytes, SWAP_WORDS)
    }

    /// A vector register in guest byte order (I8X16).
    fn vector(&mut self, register: usize) -> Value {
        if let Some(value) = self.cache.vr[register].raw {
            return value;
        }
        let value = match self.cache.vr[register].words {
            Some(words) => self.swap_words(words),
            None => self.load_state(types::I8X16, Self::vr_offset(register)),
        };
        self.cache.vr[register].raw = Some(value);
        value
    }

    /// A vector register as native words (I32X4).
    fn words(&mut self, register: usize) -> Value {
        if let Some(value) = self.cache.vr[register].words {
            return value;
        }
        let raw = self.vector(register);
        let swapped = self.swap_words(raw);
        let value = self.cast(types::I32X4, swapped);
        self.cache.vr[register].words = Some(value);
        value
    }

    fn floats(&mut self, register: usize) -> Value {
        let words = self.words(register);
        self.cast(types::F32X4, words)
    }

    fn set_vector(&mut self, register: usize, value: Value) {
        let raw = self.cast(types::I8X16, value);
        self.cache.vr[register] = Vector {
            raw: Some(raw),
            words: None,
        };
        self.cache.vr_dirty |= 1 << register;
    }

    fn set_words(&mut self, register: usize, value: Value) {
        let words = self.cast(types::I32X4, value);
        self.cache.vr[register] = Vector {
            raw: None,
            words: Some(words),
        };
        self.cache.vr_dirty |= 1 << register;
    }

    fn special(&mut self, which: fn(&mut Cache) -> &mut Option<Value>, offset: usize) -> Value {
        if let Some(value) = *which(&mut self.cache) {
            return value;
        }
        let value = self.load_state(types::I64, offset);
        *which(&mut self.cache) = Some(value);
        value
    }

    fn xer(&mut self) -> Value {
        self.special(|cache| &mut cache.xer, offset_of!(PpcState, xer))
    }

    fn ctr(&mut self) -> Value {
        self.special(|cache| &mut cache.ctr, offset_of!(PpcState, ctr))
    }

    fn lr(&mut self) -> Value {
        self.special(|cache| &mut cache.lr, offset_of!(PpcState, lr))
    }

    fn set_xer(&mut self, value: Value) {
        self.store_state(value, offset_of!(PpcState, xer));
        self.cache.xer = Some(value);
    }

    fn set_ctr(&mut self, value: Value) {
        self.store_state(value, offset_of!(PpcState, ctr));
        self.cache.ctr = Some(value);
    }

    fn set_lr(&mut self, value: Value) {
        self.store_state(value, offset_of!(PpcState, lr));
        self.cache.lr = Some(value);
    }

    /// The carry bit as an I64 of 0 or 1.
    fn carry(&mut self) -> Value {
        let xer = self.xer();
        let shifted = self.b.ins().ushr_imm(xer, 29);
        self.b.ins().band_imm(shifted, 1)
    }

    /// Sets the carry bit from an I64 of 0 or 1.
    fn set_carry(&mut self, carry: Value) {
        let xer = self.xer();
        let cleared = self.b.ins().band_imm(xer, !XER_CA);
        let bit = self.b.ins().ishl_imm(carry, 29);
        let value = self.b.ins().bor(cleared, bit);
        self.set_xer(value);
    }

    fn set_condition(&mut self, field: usize, condition: Condition) {
        self.cache.cr[field] = Some(condition);
        self.cache.cr_dirty |= 1 << field;
    }

    /// Record form of an integer instruction: the low word against zero.
    fn record(&mut self, value: Value) {
        let a = self.b.ins().ireduce(types::I32, value);
        let b = self.b.ins().iconst(types::I32, 0);
        self.set_condition(0, Condition::Integer { signed: true, a, b });
    }

    fn condition_byte(&mut self, field: usize) -> Value {
        match self.cache.cr[field] {
            Some(Condition::Byte(value)) => value,
            None => {
                let value = self.load_state(types::I8, offset_of!(PpcState, cr) + field);
                self.cache.cr[field] = Some(Condition::Byte(value));
                value
            }
            Some(condition) => {
                // Exactly one of the first three holds, or for numbers that do not compare, the last.
                let float = matches!(condition, Condition::Float { .. });
                let less = self.condition_bit(condition, 0);
                let greater = self.condition_bit(condition, 1);
                let equal = if float {
                    let equal = self.condition_bit(condition, 2);
                    let one = self.b.ins().iconst(types::I32, 1);
                    let two = self.b.ins().iconst(types::I32, 2);
                    self.b.ins().select(equal, two, one)
                } else {
                    self.b.ins().iconst(types::I32, 2)
                };
                let four = self.b.ins().iconst(types::I32, 4);
                let value = self.b.ins().select(greater, four, equal);
                let eight = self.b.ins().iconst(types::I32, 8);
                let value = self.b.ins().select(less, eight, value);
                let value = self.b.ins().ireduce(types::I8, value);
                if float {
                    value
                } else {
                    let overflow = self.condition_bit(condition, 3);
                    self.b.ins().bor(value, overflow)
                }
            }
        }
    }

    /// One bit (0 = LT, 1 = GT, 2 = EQ, 3 = SO/UN) of a field as an I8 of 0 or 1.
    fn condition_bit(&mut self, condition: Condition, bit: usize) -> Value {
        match condition {
            Condition::Byte(value) => {
                let shifted = self.b.ins().ushr_imm(value, 3 - bit as i64);
                self.b.ins().band_imm(shifted, 1)
            }
            Condition::Integer { signed, a, b } => {
                let code = match (bit, signed) {
                    (0, true) => IntCC::SignedLessThan,
                    (0, false) => IntCC::UnsignedLessThan,
                    (1, true) => IntCC::SignedGreaterThan,
                    (1, false) => IntCC::UnsignedGreaterThan,
                    (2, _) => IntCC::Equal,
                    _ => {
                        let xer = self.xer();
                        let shifted = self.b.ins().ushr_imm(xer, 31);
                        let byte = self.b.ins().ireduce(types::I8, shifted);
                        return self.b.ins().band_imm(byte, 1);
                    }
                };
                self.b.ins().icmp(code, a, b)
            }
            Condition::Float { a, b } => {
                let code = match bit {
                    0 => FloatCC::LessThan,
                    1 => FloatCC::GreaterThan,
                    2 => FloatCC::Equal,
                    _ => FloatCC::Unordered,
                };
                self.b.ins().fcmp(code, a, b)
            }
        }
    }

    fn cr_bit(&mut self, index: usize) -> Value {
        let condition = match self.cache.cr[index / 4] {
            Some(condition) => condition,
            None => Condition::Byte(self.condition_byte(index / 4)),
        };
        self.condition_bit(condition, index % 4)
    }

    /// Writes the changed registers back. The cache keeps its values (now clean).
    fn flush(&mut self) {
        let mut dirty = std::mem::take(&mut self.cache.gpr_dirty);
        while dirty != 0 {
            let register = dirty.trailing_zeros() as usize;
            dirty &= dirty - 1;
            let value = self.cache.gpr[register].expect("dirty register has a value");
            self.store_state(value, Self::gpr_offset(register));
        }
        let mut dirty = std::mem::take(&mut self.cache.fpr_dirty);
        while dirty != 0 {
            let register = dirty.trailing_zeros() as usize;
            dirty &= dirty - 1;
            let value = self.cache.fpr[register].expect("dirty register has a value");
            self.store_state(value, Self::fpr_offset(register));
        }
        let mut dirty = std::mem::take(&mut self.cache.vr_dirty);
        while dirty != 0 {
            let register = dirty.trailing_zeros() as usize;
            dirty &= dirty - 1;
            let value = self.vector(register);
            self.store_state(value, Self::vr_offset(register));
        }
        let mut dirty = std::mem::take(&mut self.cache.cr_dirty);
        while dirty != 0 {
            let field = dirty.trailing_zeros() as usize;
            dirty &= dirty - 1;
            let value = self.condition_byte(field);
            self.store_state(value, offset_of!(PpcState, cr) + field);
        }
    }

    // --- control flow -------------------------------------------------------------------------

    fn leave_at(&mut self, pc: u32, budget: Value) {
        let pc = self.b.ins().iconst(types::I32, i64::from(pc));
        self.store_state(pc, offset_of!(PpcState, pc));
        self.b.ins().return_(&[budget]);
    }

    /// Continues at a known address. Registers are flushed.
    fn go(&mut self, target: u32) {
        if let Some(block) = self.blocks.get(&target) {
            self.b.ins().jump(*block, &[]);
            if self.region.single_way.contains(&target) {
                self.inherited.insert(target, self.cache.clone());
            }
        } else {
            // A loop may go through several regions, none of which sees it.
            if target <= self.pc {
                let budget = self.b.use_var(self.budget);
                let on = self.b.create_block();
                let stop = self.b.create_block();
                self.b.set_cold_block(stop);
                let enough = self.b.ins().icmp_imm(IntCC::SignedGreaterThan, budget, 0);
                self.b.ins().brif(enough, on, &[], stop, &[]);
                self.b.switch_to_block(stop);
                self.leave_at(target, budget);
                self.b.switch_to_block(on);
            }
            let pc = self.b.ins().iconst(types::I32, i64::from(target));
            let slot = self
                .b
                .ins()
                .iconst(types::I64, self.table + i64::from(target >> 2) * 8);
            self.chain(slot, pc);
        }
    }

    /// Continues at a computed address (I32, word aligned).
    fn go_indirect(&mut self, pc: Value) {
        let index = self.b.ins().uextend(types::I64, pc);
        let offset = self.b.ins().ishl_imm(index, 1);
        let table = self.b.ins().iconst(types::I64, self.table);
        let slot = self.b.ins().iadd(table, offset);
        self.chain(slot, pc);
    }

    fn chain(&mut self, slot: Value, pc: Value) {
        let entry = self.b.ins().load(types::I64, MemFlags::trusted(), slot, 0);
        let budget = self.b.use_var(self.budget);
        let known = self.b.create_block();
        let missing = self.b.create_block();
        self.b.set_cold_block(missing);
        self.b.ins().brif(entry, known, &[], missing, &[]);
        self.b.switch_to_block(known);
        let arguments = [self.state, self.run, self.memory, self.pages, budget, pc];
        self.b
            .ins()
            .return_call_indirect(self.region_signature, entry, &arguments);
        self.b.switch_to_block(missing);
        self.store_state(pc, offset_of!(PpcState, pc));
        self.b.ins().return_(&[budget]);
    }

    /// Runs the current instruction in the interpreter; registers must be flushed. Continues in
    /// a new block when execution goes on at the next instruction.
    fn call_step(&mut self) {
        let (stop, actual) = self.step();
        let leave = self.b.create_block();
        let next = self.b.create_block();
        self.b.set_cold_block(leave);
        self.b.ins().brif(stop, leave, &[], next, &[]);
        self.b.switch_to_block(leave);
        self.b.ins().return_(&[actual]);
        self.b.switch_to_block(next);
    }

    /// The call into the interpreter: whether the region must be left, and the budget left then.
    fn step(&mut self) -> (Value, Value) {
        let step = self.b.ins().load(
            types::I64,
            MemFlags::trusted(),
            self.run,
            offset_of!(JitRun, step) as i32,
        );
        let pc = self.b.ins().iconst(types::I32, i64::from(self.pc));
        let budget = self.b.use_var(self.budget);
        // The block was charged in full; the instructions after this one have not run.
        let actual = self.b.ins().iadd_imm(budget, self.rest);
        let call = self
            .b
            .ins()
            .call_indirect(self.step_signature, step, &[self.run, pc, actual]);
        (self.b.inst_results(call)[0], actual)
    }

    /// The whole instruction is left to the interpreter.
    fn interpret(&mut self) -> bool {
        self.flush();
        self.call_step();
        self.cache = Cache::default();
        false
    }

    fn condition_of_branch(&mut self, instruction: u32, with_counter: bool) -> Option<Value> {
        let bo = (instruction >> 21) & 0x1F;
        let bi = ((instruction >> 16) & 0x1F) as usize;
        let mut condition = None;
        if bo & 4 == 0 && with_counter {
            let ctr = self.ctr();
            let ctr = self.b.ins().iadd_imm(ctr, -1);
            self.set_ctr(ctr);
            let low = self.b.ins().ireduce(types::I32, ctr);
            let code = if bo & 2 != 0 {
                IntCC::Equal
            } else {
                IntCC::NotEqual
            };
            condition = Some(self.b.ins().icmp_imm(code, low, 0));
        }
        if bo & 0x10 == 0 {
            let mut bit = self.cr_bit(bi);
            if bo & 8 == 0 {
                bit = self.b.ins().bxor_imm(bit, 1);
            }
            condition = Some(match condition {
                Some(other) => self.b.ins().band(other, bit),
                None => bit,
            });
        }
        condition
    }

    fn branch(&mut self, instruction: u32) -> bool {
        let next = self.pc.wrapping_add(4);
        let flow = flow(self.pc, instruction);
        let opcode = instruction >> 26;
        // The target of an indirect branch is read before LR changes.
        let indirect = if opcode == 19 {
            let register = if (instruction >> 1) & 0x3FF == 16 {
                self.lr()
            } else {
                self.ctr()
            };
            let low = self.b.ins().ireduce(types::I32, register);
            Some(self.b.ins().band_imm(low, !3))
        } else {
            None
        };
        let to_counter = opcode == 19 && (instruction >> 1) & 0x3FF == 528;
        let condition = if opcode == 18 {
            None
        } else {
            self.condition_of_branch(instruction, !to_counter)
        };
        if instruction & 1 != 0 {
            let link = self.b.ins().iconst(types::I64, i64::from(next));
            self.set_lr(link);
        }
        self.cache.cr_dirty &= self.conditions_after;
        self.flush();
        if let Some(condition) = condition {
            let taken = self.b.create_block();
            let other = self.b.create_block();
            self.b.ins().brif(condition, taken, &[], other, &[]);
            self.b.switch_to_block(other);
            self.go(next);
            self.b.switch_to_block(taken);
        }
        match (flow, indirect) {
            (Flow::Branch(target, _) | Flow::Call(target, _), _) => self.go(target),
            (_, Some(target)) => self.go_indirect(target),
            _ => unreachable!("not a branch"),
        }
        true
    }

    // --- memory -------------------------------------------------------------------------------

    fn address(&mut self, base: Value, offset: i64) -> Value {
        let sum = self.b.ins().iadd_imm(base, offset);
        let low = self.b.ins().ireduce(types::I32, sum);
        self.b.ins().uextend(types::I64, low)
    }

    /// RA|0 + RB, or RA|0 + displacement, as a zero-extended 32-bit address.
    fn indexed(&mut self, ra: usize, rb: usize) -> Value {
        let base = self.gpr_or_zero(ra);
        let index = self.gpr(rb);
        let sum = self.b.ins().iadd(base, index);
        self.address(sum, 0)
    }

    /// Goes on if `usual` holds. Otherwise the interpreter executes the instruction, and the
    /// region is left.
    fn require(&mut self, usual: Value) {
        let fast_block = self.b.create_block();
        let slow_block = self.b.create_block();
        self.b.set_cold_block(slow_block);
        self.b.ins().brif(usual, fast_block, &[], slow_block, &[]);

        self.b.switch_to_block(slow_block);
        // The write-back below belongs to this path only.
        let cache = self.cache.clone();
        self.flush();
        let (_, left) = self.step();
        self.b.ins().return_(&[left]);
        self.cache = cache;

        self.b.switch_to_block(fast_block);
    }

    /// lwarx, ldarx, stwcx. and stdcx.
    fn reserved_access(&mut self, instruction: u32) -> bool {
        let rt = ((instruction >> 21) & 0x1F) as usize;
        let ra = ((instruction >> 16) & 0x1F) as usize;
        let rb = ((instruction >> 11) & 0x1F) as usize;
        let extended = (instruction >> 1) & 0x3FF;
        let load = matches!(extended, 20 | 84);
        if load == (instruction & 1 != 0) {
            return self.interpret();
        }
        let (ty, width) = if matches!(extended, 20 | 150) {
            (types::I32, 4)
        } else {
            (types::I64, 8)
        };
        let at = |field: usize| offset_of!(PpcState, reservation) + field;
        let (address_at, width_at, observed_at) = (
            at(offset_of!(Reservation, address)),
            at(offset_of!(Reservation, width)),
            at(offset_of!(Reservation, observed)),
        );
        let address = self.indexed(ra, rb);
        let offset = self.b.ins().band_imm(address, width - 1);
        let aligned = self.b.ins().icmp_imm(IntCC::Equal, offset, 0);
        self.require(aligned);
        let low_address = self.b.ins().ireduce(types::I32, address);
        if load {
            let value = self.access(address, false, |this, host| {
                let value = this.b.ins().atomic_load(ty, this.guest, host);
                this.b.ins().bswap(value)
            });
            let value = if width == 4 {
                self.b.ins().uextend(types::I64, value)
            } else {
                value
            };
            let width = self.b.ins().iconst(types::I32, width);
            self.store_state(low_address, address_at);
            self.store_state(width, width_at);
            self.store_state(value, observed_at);
            self.set_gpr(rt, value);
            return false;
        }
        let new = self.gpr(rt);
        let stored = self.access(address, true, |this, host| {
            let reserved = this.load_state(types::I32, address_at);
            let reserved_width = this.load_state(types::I32, width_at);
            let expected = this.load_state(ty, observed_at);
            let same_address = this.b.ins().icmp(IntCC::Equal, reserved, low_address);
            let same_width = this.b.ins().icmp_imm(IntCC::Equal, reserved_width, width);
            let matches = this.b.ins().band(same_address, same_width);
            let none = this.b.ins().iconst(types::I32, 0);
            this.store_state(none, width_at);
            let exchange = this.b.create_block();
            let done = this.b.create_block();
            this.b.append_block_param(done, types::I8);
            let failed = this.b.ins().iconst(types::I8, 0);
            this.b
                .ins()
                .brif(matches, exchange, &[], done, &[failed.into()]);
            this.b.switch_to_block(exchange);
            let new = if width == 4 {
                this.b.ins().ireduce(ty, new)
            } else {
                new
            };
            let expected = this.b.ins().bswap(expected);
            let new = this.b.ins().bswap(new);
            let found = this.b.ins().atomic_cas(this.guest, host, expected, new);
            let stored = this.b.ins().icmp(IntCC::Equal, found, expected);
            this.b.ins().jump(done, &[stored.into()]);
            this.b.switch_to_block(done);
            this.b.block_params(done)[0]
        });
        let xer = self.xer();
        let overflow = self.b.ins().ushr_imm(xer, 31);
        let overflow = self.b.ins().ireduce(types::I8, overflow);
        let overflow = self.b.ins().band_imm(overflow, 1);
        let equal = self.b.ins().ishl_imm(stored, 1);
        let field = self.b.ins().bor(equal, overflow);
        self.set_condition(0, Condition::Byte(field));
        false
    }

    /// mfmsr, and the form of mtmsrd that only changes EE and RI. Neither bit matters to
    /// recompiled code: it never runs with an interrupt pending.
    fn machine_state(&mut self, rt: usize, write: bool) {
        const CHANGED: i64 = 1 << 15 | 1 << 1;
        let state = self.load_state(types::I64, offset_of!(PpcState, msr));
        let user = self.b.ins().band_imm(state, PPC_MSR_PR as i64);
        let privileged = self.b.ins().icmp_imm(IntCC::Equal, user, 0);
        self.require(privileged);
        if write {
            let value = self.gpr(rt);
            let new = self.b.ins().band_imm(value, CHANGED);
            let kept = self.b.ins().band_imm(state, !CHANGED);
            let state = self.b.ins().bor(kept, new);
            self.store_state(state, offset_of!(PpcState, msr));
        } else {
            self.set_gpr(rt, state);
        }
    }

    /// Emits the page check; `fast` runs on ordinary memory and gives the loaded value (if any).
    /// Otherwise the interpreter executes the instruction and the region is left: what follows
    /// may rely on the check.
    fn access<T>(
        &mut self,
        address: Value,
        write: bool,
        fast: impl FnOnce(&mut Self, Value) -> T,
    ) -> T {
        let origin = self.origin.take();
        if !origin.is_some_and(|origin| self.cache.is_checked(origin, write)) {
            let page = self.b.ins().ushr_imm(address, 12);
            let slot = self.b.ins().iadd(self.pages, page);
            let flags = self.b.ins().load(types::I8, MemFlags::trusted(), slot, 0);
            let direct = if write {
                // Writable is the bit below the sign, which says that the page has compiled code.
                const { assert!(PAGE_COMPILED == 0x80 && PAGE_LOOSE_WRITE == 0x40) };
                let least = i64::from(PAGE_LOOSE_WRITE);
                self.b
                    .ins()
                    .icmp_imm(IntCC::SignedGreaterThanOrEqual, flags, least)
            } else {
                self.b.ins().band_imm(flags, i64::from(PAGE_LOOSE_READ))
            };
            self.require(direct);
            if let Some((base, displacement)) = origin {
                self.cache.checked.push((base, displacement, write));
            }
        }
        let host = self.b.ins().iadd(self.memory, address);
        fast(self, host)
    }

    fn load_gpr(&mut self, rt: usize, address: Value, ty: Type, signed: bool, reversed: bool) {
        let value = self.access(address, false, |this, host| {
            let mut value = this.b.ins().load(ty, this.guest, host, 0);
            if ty != types::I8 && !reversed {
                value = this.b.ins().bswap(value);
            }
            match (ty, signed) {
                (types::I64, _) => value,
                (_, true) => this.b.ins().sextend(types::I64, value),
                (_, false) => this.b.ins().uextend(types::I64, value),
            }
        });
        self.set_gpr(rt, value);
    }

    fn store_gpr(&mut self, rs: usize, address: Value, ty: Type, reversed: bool) {
        let value = self.gpr(rs);
        self.access(address, true, |this, host| {
            let mut value = if ty == types::I64 {
                value
            } else {
                this.b.ins().ireduce(ty, value)
            };
            if ty != types::I8 && !reversed {
                value = this.b.ins().bswap(value);
            }
            this.b.ins().store(this.guest, value, host, 0);
        });
    }

    fn load_fpr(&mut self, frt: usize, address: Value, single: bool) {
        let value = self.access(address, false, |this, host| {
            let (integer, float) = if single {
                (types::I32, types::F32)
            } else {
                (types::I64, types::F64)
            };
            let raw = this.b.ins().load(integer, this.guest, host, 0);
            let raw = this.b.ins().bswap(raw);
            let value = this.cast(float, raw);
            if single {
                this.b.ins().fpromote(types::F64, value)
            } else {
                value
            }
        });
        self.set_fpr(frt, value);
    }

    fn store_fpr(&mut self, frs: usize, address: Value, single: bool) {
        let value = self.fpr(frs);
        self.access(address, true, |this, host| {
            let raw = if single {
                let value = this.b.ins().fdemote(types::F32, value);
                this.cast(types::I32, value)
            } else {
                this.cast(types::I64, value)
            };
            let raw = this.b.ins().bswap(raw);
            this.b.ins().store(this.guest, raw, host, 0);
        });
    }

    fn d_form_memory(&mut self, instruction: u32) -> bool {
        let opcode = instruction >> 26;
        let rt = ((instruction >> 21) & 0x1F) as usize;
        let ra = ((instruction >> 16) & 0x1F) as usize;
        let (displacement, update) = match opcode {
            58 | 62 => (
                i64::from((instruction & 0xFFFC) as u16 as i16),
                instruction & 3 == 1,
            ),
            _ => (i64::from(instruction as u16 as i16), opcode & 1 != 0),
        };
        let load = matches!(opcode, 32..=35 | 40..=43 | 48..=51 | 58);
        if matches!(opcode, 46 | 47)
            || (update && (ra == 0 || (load && opcode < 48 && ra == rt)))
            || (matches!(opcode, 58) && (instruction & 3 == 3 || (update && ra == rt)))
            || (opcode == 62 && instruction & 3 > 1)
        {
            return self.interpret();
        }
        let base = self.gpr_or_zero(ra);
        let address = self.address(base, displacement);
        self.origin = Some((base, displacement));
        match opcode {
            32 | 33 => self.load_gpr(rt, address, types::I32, false, false),
            34 | 35 => self.load_gpr(rt, address, types::I8, false, false),
            40 | 41 => self.load_gpr(rt, address, types::I16, false, false),
            42 | 43 => self.load_gpr(rt, address, types::I16, true, false),
            58 if instruction & 3 == 2 => self.load_gpr(rt, address, types::I32, true, false),
            58 => self.load_gpr(rt, address, types::I64, false, false),
            36 | 37 => self.store_gpr(rt, address, types::I32, false),
            38 | 39 => self.store_gpr(rt, address, types::I8, false),
            44 | 45 => self.store_gpr(rt, address, types::I16, false),
            62 => self.store_gpr(rt, address, types::I64, false),
            48 | 49 => self.load_fpr(rt, address, true),
            50 | 51 => self.load_fpr(rt, address, false),
            52 | 53 => self.store_fpr(rt, address, true),
            _ => self.store_fpr(rt, address, false),
        }
        if update {
            self.set_gpr(ra, address);
        }
        false
    }

    // --- instructions -------------------------------------------------------------------------

    /// Translates one instruction; `true` if it ended the block.
    fn instruction(&mut self, instruction: u32) -> bool {
        let opcode = instruction >> 26;
        let rt = ((instruction >> 21) & 0x1F) as usize;
        let ra = ((instruction >> 16) & 0x1F) as usize;
        let signed = i64::from(instruction as u16 as i16);
        let unsigned = i64::from(instruction & 0xFFFF);
        let record = instruction & 1 != 0;
        if crate::kernel::trace_pc_addresses().contains(&self.pc)
            && flow(self.pc, instruction) == Flow::Next
        {
            return self.interpret();
        }
        match opcode {
            3 if rt != 0x1F => {
                let a = self.gpr32(ra);
                let b = self.b.ins().iconst(types::I32, signed & 0xFFFF_FFFF);
                self.trap(rt, a, b);
            }
            4..=6 => return self.vector_instruction(instruction),
            7 => {
                let a = self.gpr(ra);
                let value = self.b.ins().imul_imm(a, signed);
                self.set_gpr(rt, value);
            }
            8 => {
                let a = self.gpr(ra);
                let immediate = self.b.ins().iconst(types::I64, signed);
                let value = self.b.ins().isub(immediate, a);
                let a_low = self.gpr32(ra);
                // Carry of ~a + imm + 1 over 32 bits: no borrow in imm - a.
                let borrow_free = self.b.ins().icmp_imm(
                    IntCC::UnsignedLessThanOrEqual,
                    a_low,
                    i64::from(signed as i32),
                );
                let carry = self.b.ins().uextend(types::I64, borrow_free);
                self.set_carry(carry);
                self.set_gpr(rt, value);
            }
            10 | 11 => {
                let field = rt >> 2;
                let wide = rt & 1 != 0;
                let immediate = if opcode == 10 { unsigned } else { signed };
                let (a, ty) = if wide {
                    (self.gpr(ra), types::I64)
                } else {
                    (self.gpr32(ra), types::I32)
                };
                let b = self.constant(ty, immediate);
                self.set_condition(
                    field,
                    Condition::Integer {
                        signed: opcode == 11,
                        a,
                        b,
                    },
                );
            }
            12 | 13 => {
                let a = self.gpr(ra);
                let value = self.b.ins().iadd_imm(a, signed);
                let a_low = self.gpr32(ra);
                let low = self.b.ins().ireduce(types::I32, value);
                let carry = self.b.ins().icmp(IntCC::UnsignedLessThan, low, a_low);
                let carry = self.b.ins().uextend(types::I64, carry);
                self.set_carry(carry);
                self.set_gpr(rt, value);
                if opcode == 13 {
                    self.record(value);
                }
            }
            14 | 15 => {
                let immediate = if opcode == 15 { signed << 16 } else { signed };
                let value = if ra == 0 {
                    self.b.ins().iconst(types::I64, immediate)
                } else {
                    let a = self.gpr(ra);
                    self.b.ins().iadd_imm(a, immediate)
                };
                self.set_gpr(rt, value);
            }
            16 | 18 => return self.branch(instruction),
            17 => {
                self.flush();
                self.call_step();
                self.go(self.pc.wrapping_add(4));
                return true;
            }
            19 => return self.condition_instruction(instruction),
            20 | 21 | 23 => {
                let begin = (instruction >> 6) & 0x1F;
                let end = (instruction >> 1) & 0x1F;
                // MASK(MB + 32, ME + 32) over 64 bits; it wraps into the upper half.
                let from = u64::MAX >> (begin + 32);
                let to = u64::MAX << (31 - end);
                let mask = if begin <= end { from & to } else { from | to };
                let source = self.gpr32(rt);
                let rotated = if opcode == 23 {
                    let amount = self.gpr32(((instruction >> 11) & 0x1F) as usize);
                    self.b.ins().rotl(source, amount)
                } else {
                    self.b
                        .ins()
                        .rotl_imm(source, i64::from((instruction >> 11) & 0x1F))
                };
                let word = self.b.ins().uextend(types::I64, rotated);
                let word = if mask >> 32 != 0 {
                    let high = self.b.ins().ishl_imm(word, 32);
                    self.b.ins().bor(word, high)
                } else {
                    word
                };
                let mut value = self.b.ins().band_imm(word, mask as i64);
                if opcode == 20 {
                    let old = self.gpr(ra);
                    let kept = self.b.ins().band_imm(old, !mask as i64);
                    value = self.b.ins().bor(kept, value);
                }
                self.set_gpr(ra, value);
                if record {
                    self.record(value);
                }
            }
            24..=29 => {
                let source = self.gpr(rt);
                let immediate = if opcode & 1 != 0 {
                    unsigned << 16
                } else {
                    unsigned
                };
                let value = match opcode {
                    24 | 25 if immediate == 0 => source,
                    24 | 25 => self.b.ins().bor_imm(source, immediate),
                    26 | 27 => self.b.ins().bxor_imm(source, immediate),
                    _ => self.b.ins().band_imm(source, immediate),
                };
                self.set_gpr(ra, value);
                if opcode >= 28 {
                    self.record(value);
                }
            }
            30 => self.rotate_doubleword(instruction),
            31 => return self.integer_instruction(instruction),
            32..=55 | 58 | 62 => return self.d_form_memory(instruction),
            59 | 63 => return self.float_instruction(instruction),
            _ => return self.interpret(),
        }
        false
    }

    fn rotate_doubleword(&mut self, instruction: u32) {
        let rs = ((instruction >> 21) & 0x1F) as usize;
        let ra = ((instruction >> 16) & 0x1F) as usize;
        let rb = ((instruction >> 11) & 0x1F) as usize;
        let shift = ((instruction >> 11) & 0x1F) | ((instruction & 2) << 4);
        let bound = ((instruction >> 6) & 0x1F) | (instruction & 0x20);
        let source = self.gpr(rs);
        let kind = (instruction >> 2) & 7;
        let left = u64::MAX >> bound;
        let right = u64::MAX << (63 - bound);
        let (rotated, mask) = if kind >= 4 {
            let amount = self.gpr(rb);
            let rotated = self.b.ins().rotl(source, amount);
            (rotated, if instruction & 2 != 0 { right } else { left })
        } else {
            let rotated = self.b.ins().rotl_imm(source, i64::from(shift));
            let end = u64::MAX << shift;
            let begin_to_shift = if bound <= 63 - shift {
                left & end
            } else {
                left | end
            };
            (
                rotated,
                match kind {
                    0 => left,
                    1 => right,
                    _ => begin_to_shift,
                },
            )
        };
        let mut value = self.b.ins().band_imm(rotated, mask as i64);
        if kind == 3 {
            let old = self.gpr(ra);
            let kept = self.b.ins().band_imm(old, !mask as i64);
            value = self.b.ins().bor(kept, value);
        }
        self.set_gpr(ra, value);
        if instruction & 1 != 0 {
            self.record(value);
        }
    }

    fn condition_instruction(&mut self, instruction: u32) -> bool {
        let extended = (instruction >> 1) & 0x3FF;
        let bt = ((instruction >> 21) & 0x1F) as usize;
        let ba = ((instruction >> 16) & 0x1F) as usize;
        let bb = ((instruction >> 11) & 0x1F) as usize;
        match extended {
            16 | 528 => return self.branch(instruction),
            150 => {}
            0 => {
                let value = self.condition_byte(ba >> 2);
                self.set_condition(bt >> 2, Condition::Byte(value));
            }
            257 | 129 | 289 | 225 | 33 | 449 | 417 | 193 => {
                let a = self.cr_bit(ba);
                let b = self.cr_bit(bb);
                let not_b = self.b.ins().bxor_imm(b, 1);
                let bit = match extended {
                    257 => self.b.ins().band(a, b),
                    129 => self.b.ins().band(a, not_b),
                    289 => self.b.ins().bxor(a, not_b),
                    225 => {
                        let both = self.b.ins().band(a, b);
                        self.b.ins().bxor_imm(both, 1)
                    }
                    33 => {
                        let any = self.b.ins().bor(a, b);
                        self.b.ins().bxor_imm(any, 1)
                    }
                    449 => self.b.ins().bor(a, b),
                    417 => self.b.ins().bor(a, not_b),
                    _ => self.b.ins().bxor(a, b),
                };
                let field = self.condition_byte(bt / 4);
                let position = 3 - (bt % 4) as i64;
                let cleared = self.b.ins().band_imm(field, 0xF & !(1 << position));
                let placed = self.b.ins().ishl_imm(bit, position);
                let value = self.b.ins().bor(cleared, placed);
                self.set_condition(bt / 4, Condition::Byte(value));
            }
            18 | 274 => {
                self.flush();
                self.call_step();
                self.go(self.pc.wrapping_add(4));
                return true;
            }
            _ => return self.interpret(),
        }
        false
    }

    /// `a + b + carry` (carry an I64 of 0/1), setting XER[CA] from the low words.
    fn add_with_carry(&mut self, a: Value, b: Value, carry: Value) -> Value {
        let sum = self.b.ins().iadd(a, b);
        let value = self.b.ins().iadd(sum, carry);
        let a_low = self.b.ins().band_imm(a, 0xFFFF_FFFF);
        let b_low = self.b.ins().band_imm(b, 0xFFFF_FFFF);
        let low = self.b.ins().iadd(a_low, b_low);
        let low = self.b.ins().iadd(low, carry);
        let out = self.b.ins().ushr_imm(low, 32);
        self.set_carry(out);
        value
    }

    fn divide(&mut self, a: Value, b: Value, signed: bool) -> Value {
        let ty = self.b.func.dfg.value_type(a);
        let mut invalid = self.b.ins().icmp_imm(IntCC::Equal, b, 0);
        if signed {
            let minimum = if ty == types::I32 {
                i64::from(i32::MIN)
            } else {
                i64::MIN
            };
            let lowest = self.b.ins().icmp_imm(IntCC::Equal, a, minimum);
            let negative = self.b.ins().icmp_imm(IntCC::Equal, b, -1);
            let overflow = self.b.ins().band(lowest, negative);
            invalid = self.b.ins().bor(invalid, overflow);
        }
        let one = self.b.ins().iconst(ty, 1);
        let zero = self.b.ins().iconst(ty, 0);
        let divisor = self.b.ins().select(invalid, one, b);
        let quotient = if signed {
            self.b.ins().sdiv(a, divisor)
        } else {
            self.b.ins().udiv(a, divisor)
        };
        self.b.ins().select(invalid, zero, quotient)
    }

    /// tw/twi: the interpreter raises the exception.
    fn trap(&mut self, conditions: usize, a: Value, b: Value) {
        let mut trapped = None;
        for (bit, code) in [
            (0x10, IntCC::SignedLessThan),
            (0x08, IntCC::SignedGreaterThan),
            (0x04, IntCC::Equal),
            (0x02, IntCC::UnsignedLessThan),
            (0x01, IntCC::UnsignedGreaterThan),
        ] {
            if conditions & bit != 0 {
                let holds = self.b.ins().icmp(code, a, b);
                trapped = Some(match trapped {
                    Some(other) => self.b.ins().bor(other, holds),
                    None => holds,
                });
            }
        }
        let Some(trapped) = trapped else { return };
        let raise = self.b.create_block();
        let done = self.b.create_block();
        self.b.set_cold_block(raise);
        self.b.ins().brif(trapped, raise, &[], done, &[]);
        self.b.switch_to_block(raise);
        // The write-back below belongs to this path only.
        let cache = self.cache.clone();
        self.flush();
        self.call_step();
        self.b.ins().jump(done, &[]);
        self.cache = cache;
        self.b.switch_to_block(done);
    }

    /// tw, mfcr/mfocrf and mtcrf/mtocrf.
    fn trap_or_condition_move(&mut self, instruction: u32) -> bool {
        let rt = ((instruction >> 21) & 0x1F) as usize;
        let extended = (instruction >> 1) & 0x3FF;
        if extended == 4 {
            if rt == 0x1F {
                return self.interpret();
            }
            let a = self.gpr32(((instruction >> 16) & 0x1F) as usize);
            let b = self.gpr32(((instruction >> 11) & 0x1F) as usize);
            self.trap(rt, a, b);
            return false;
        }
        let one = instruction & (1 << 20) != 0;
        let mut fields = (instruction >> 12) & 0xFF;
        if one && fields.count_ones() != 1 {
            return self.interpret();
        }
        if extended == 19 && !one {
            fields = 0xFF;
        }
        let selected = (0..8_usize).filter(|field| fields & (0x80 >> field) != 0);
        if extended == 19 {
            let mut value = self.b.ins().iconst(types::I64, 0);
            for field in selected {
                let bits = self.condition_byte(field);
                let bits = self.b.ins().uextend(types::I64, bits);
                let bits = self.b.ins().ishl_imm(bits, 28 - 4 * field as i64);
                value = self.b.ins().bor(value, bits);
            }
            self.set_gpr(rt, value);
        } else {
            let source = self.gpr32(rt);
            for field in selected {
                let bits = self.b.ins().ushr_imm(source, 28 - 4 * field as i64);
                let bits = self.b.ins().ireduce(types::I8, bits);
                let bits = self.b.ins().band_imm(bits, 0xF);
                self.set_condition(field, Condition::Byte(bits));
            }
        }
        false
    }

    fn integer_instruction(&mut self, instruction: u32) -> bool {
        let rt = ((instruction >> 21) & 0x1F) as usize;
        let ra = ((instruction >> 16) & 0x1F) as usize;
        let rb = ((instruction >> 11) & 0x1F) as usize;
        let record = instruction & 1 != 0;
        let extended = (instruction >> 1) & 0x3FF;
        let zero = |this: &mut Self| this.b.ins().iconst(types::I64, 0);
        if !record && matches!(extended, 4 | 19 | 144) {
            return self.trap_or_condition_move(instruction);
        }
        match extended {
            20 | 84 | 150 | 214 => return self.reserved_access(instruction),
            83 if instruction & 0x001F_F801 == 0 => {
                self.machine_state(rt, false);
                return false;
            }
            178 if instruction & 0x001F_F801 == 1 << 16 => {
                self.machine_state(rt, true);
                return false;
            }
            _ => {}
        }
        // Results written to RT.
        let to_rt = match extended {
            266 => {
                let (a, b) = (self.gpr(ra), self.gpr(rb));
                Some(self.b.ins().iadd(a, b))
            }
            40 => {
                let (a, b) = (self.gpr(ra), self.gpr(rb));
                Some(self.b.ins().isub(b, a))
            }
            104 => {
                let a = self.gpr(ra);
                Some(self.b.ins().ineg(a))
            }
            10 | 138 | 202 | 234 | 8 | 136 | 200 | 232 => {
                let subtract = matches!(extended, 8 | 136 | 200 | 232);
                let mut a = self.gpr(ra);
                if subtract {
                    a = self.b.ins().bnot(a);
                }
                let b = match extended {
                    202 | 200 => zero(self),
                    234 | 232 => self.b.ins().iconst(types::I64, -1),
                    _ => self.gpr(rb),
                };
                let carry = match extended {
                    10 => zero(self),
                    8 => self.b.ins().iconst(types::I64, 1),
                    _ => self.carry(),
                };
                Some(self.add_with_carry(a, b, carry))
            }
            235 => {
                let (a, b) = (self.gpr32(ra), self.gpr32(rb));
                let a = self.b.ins().sextend(types::I64, a);
                let b = self.b.ins().sextend(types::I64, b);
                Some(self.b.ins().imul(a, b))
            }
            75 | 11 => {
                let (a, b) = (self.gpr32(ra), self.gpr32(rb));
                Some(if extended == 75 {
                    let a = self.b.ins().sextend(types::I64, a);
                    let b = self.b.ins().sextend(types::I64, b);
                    let product = self.b.ins().imul(a, b);
                    self.b.ins().sshr_imm(product, 32)
                } else {
                    let a = self.b.ins().uextend(types::I64, a);
                    let b = self.b.ins().uextend(types::I64, b);
                    let product = self.b.ins().imul(a, b);
                    self.b.ins().ushr_imm(product, 32)
                })
            }
            233 => {
                let (a, b) = (self.gpr(ra), self.gpr(rb));
                Some(self.b.ins().imul(a, b))
            }
            73 | 9 => {
                let (a, b) = (self.gpr(ra), self.gpr(rb));
                Some(if extended == 73 {
                    self.b.ins().smulhi(a, b)
                } else {
                    self.b.ins().umulhi(a, b)
                })
            }
            491 | 459 => {
                let (a, b) = (self.gpr32(ra), self.gpr32(rb));
                let value = self.divide(a, b, extended == 491);
                Some(self.b.ins().uextend(types::I64, value))
            }
            489 | 457 => {
                let (a, b) = (self.gpr(ra), self.gpr(rb));
                Some(self.divide(a, b, extended == 489))
            }
            _ => None,
        };
        if let Some(value) = to_rt {
            self.set_gpr(rt, value);
            if record {
                self.record(value);
            }
            return false;
        }
        // Results written to RA.
        let to_ra = match extended {
            28 | 60 | 444 | 412 | 316 | 124 | 476 | 284 => {
                let (s, b) = (self.gpr(rt), self.gpr(rb));
                Some(match extended {
                    28 => self.b.ins().band(s, b),
                    60 => self.b.ins().band_not(s, b),
                    444 if rt == rb => s,
                    444 => self.b.ins().bor(s, b),
                    412 => self.b.ins().bor_not(s, b),
                    316 => self.b.ins().bxor(s, b),
                    124 => {
                        let any = self.b.ins().bor(s, b);
                        self.b.ins().bnot(any)
                    }
                    476 => {
                        let both = self.b.ins().band(s, b);
                        self.b.ins().bnot(both)
                    }
                    _ => {
                        let differ = self.b.ins().bxor(s, b);
                        self.b.ins().bnot(differ)
                    }
                })
            }
            24 | 536 => {
                let source = self.gpr(rt);
                let source = self.b.ins().band_imm(source, 0xFFFF_FFFF);
                let amount = self.gpr(rb);
                let amount = self.b.ins().band_imm(amount, 63);
                Some(if extended == 24 {
                    let shifted = self.b.ins().ishl(source, amount);
                    self.b.ins().band_imm(shifted, 0xFFFF_FFFF)
                } else {
                    self.b.ins().ushr(source, amount)
                })
            }
            27 | 539 => {
                let source = self.gpr(rt);
                let amount = self.gpr(rb);
                let shifted = if extended == 27 {
                    self.b.ins().ishl(source, amount)
                } else {
                    self.b.ins().ushr(source, amount)
                };
                let large = self.b.ins().band_imm(amount, 64);
                let none = zero(self);
                Some(self.b.ins().select(large, none, shifted))
            }
            792 | 824 | 794 | 826 | 827 => {
                let word = matches!(extended, 792 | 824);
                let source = if word {
                    let low = self.gpr32(rt);
                    self.b.ins().sextend(types::I64, low)
                } else {
                    self.gpr(rt)
                };
                let amount = match extended {
                    824 => self.b.ins().iconst(types::I64, rb as i64),
                    826 | 827 => self
                        .b
                        .ins()
                        .iconst(types::I64, (rb as i64) | i64::from((instruction & 2) << 4)),
                    792 => {
                        let amount = self.gpr(rb);
                        self.b.ins().band_imm(amount, 63)
                    }
                    _ => {
                        let amount = self.gpr(rb);
                        let amount = self.b.ins().band_imm(amount, 127);
                        let most = self.b.ins().iconst(types::I64, 63);
                        self.b.ins().umin(amount, most)
                    }
                };
                let value = self.b.ins().sshr(source, amount);
                // Carry: a negative source that lost one bits.
                let back = self.b.ins().ishl(value, amount);
                let mut lost = self.b.ins().icmp(IntCC::NotEqual, back, source);
                if extended == 794 {
                    let amount = self.gpr(rb);
                    let large = self.b.ins().band_imm(amount, 64);
                    let large = self.b.ins().icmp_imm(IntCC::NotEqual, large, 0);
                    lost = self.b.ins().bor(lost, large);
                }
                let negative = self.b.ins().icmp_imm(IntCC::SignedLessThan, source, 0);
                let carry = self.b.ins().band(lost, negative);
                let carry = self.b.ins().uextend(types::I64, carry);
                self.set_carry(carry);
                Some(value)
            }
            954 | 922 | 986 => {
                let source = self.gpr(rt);
                let ty = match extended {
                    954 => types::I8,
                    922 => types::I16,
                    _ => types::I32,
                };
                let low = self.b.ins().ireduce(ty, source);
                Some(self.b.ins().sextend(types::I64, low))
            }
            26 => {
                let source = self.gpr32(rt);
                let count = self.b.ins().clz(source);
                Some(self.b.ins().uextend(types::I64, count))
            }
            58 => {
                let source = self.gpr(rt);
                Some(self.b.ins().clz(source))
            }
            _ => None,
        };
        if let Some(value) = to_ra {
            self.set_gpr(ra, value);
            if record {
                self.record(value);
            }
            return false;
        }
        match extended {
            0 | 32 => {
                let (a, b) = if rt & 1 != 0 {
                    (self.gpr(ra), self.gpr(rb))
                } else {
                    (self.gpr32(ra), self.gpr32(rb))
                };
                self.set_condition(
                    rt >> 2,
                    Condition::Integer {
                        signed: extended == 0,
                        a,
                        b,
                    },
                );
            }
            // Cache hints and barriers.
            // sync (not lwsync, which the host's memory order already gives).
            598 if (instruction >> 21) & 3 == 0 => {
                self.b.ins().fence();
            }
            54 | 86 | 246 | 278 | 598 | 854 => {}
            19 if instruction & (1 << 20) == 0 => {
                let mut value = zero(self);
                for field in 0..8 {
                    let byte = self.condition_byte(field);
                    let wide = self.b.ins().uextend(types::I64, byte);
                    let placed = self.b.ins().ishl_imm(wide, 28 - 4 * field as i64);
                    value = self.b.ins().bor(value, placed);
                }
                self.set_gpr(rt, value);
            }
            144 if instruction & (1 << 20) == 0 => {
                let source = self.gpr(rt);
                let fields = (instruction >> 12) & 0xFF;
                for field in 0..8 {
                    if fields & (0x80 >> field) != 0 {
                        let shifted = self.b.ins().ushr_imm(source, 28 - 4 * i64::from(field));
                        let byte = self.b.ins().ireduce(types::I8, shifted);
                        let byte = self.b.ins().band_imm(byte, 0xF);
                        self.set_condition(field as usize, Condition::Byte(byte));
                    }
                }
            }
            339 | 467 => {
                let register = ra | rb << 5;
                match (extended, register) {
                    (339, 8) => {
                        let value = self.lr();
                        self.set_gpr(rt, value);
                    }
                    (339, 9) => {
                        let value = self.ctr();
                        self.set_gpr(rt, value);
                    }
                    (467, 8) => {
                        let value = self.gpr(rt);
                        self.set_lr(value);
                    }
                    (467, 9) => {
                        let value = self.gpr(rt);
                        self.set_ctr(value);
                    }
                    _ => return self.interpret(),
                }
            }
            1014 => {
                let size: i64 = if rt == 1 { 128 } else { 32 };
                let address = self.indexed(ra, rb);
                let start = self.b.ins().band_imm(address, 0xFFFF_FFFF & !(size - 1));
                self.access(start, true, |this, host| {
                    let zeroes = this.b.func.dfg.constants.insert(vec![0_u8; 16].into());
                    let zeroes = this.b.ins().vconst(types::I8X16, zeroes);
                    for offset in (0..size).step_by(16) {
                        this.b.ins().store(this.guest, zeroes, host, offset as i32);
                    }
                });
            }
            _ => return self.indexed_memory(instruction),
        }
        false
    }

    fn indexed_memory(&mut self, instruction: u32) -> bool {
        let rt = ((instruction >> 21) & 0x1F) as usize;
        let ra = ((instruction >> 16) & 0x1F) as usize;
        let rb = ((instruction >> 11) & 0x1F) as usize;
        let extended = (instruction >> 1) & 0x3FF;
        let load = matches!(
            extended,
            23 | 55 | 87 | 119 | 279 | 311 | 343 | 375 | 341 | 373 | 21 | 53
        );
        let update = matches!(
            extended,
            55 | 119 | 311 | 375 | 373 | 53 | 183 | 247 | 439 | 181 | 567 | 631 | 695 | 759
        );
        let known = load
            || matches!(
                extended,
                151 | 183
                    | 215
                    | 247
                    | 407
                    | 439
                    | 149
                    | 181
                    | 534
                    | 662
                    | 790
                    | 918
                    | 532
                    | 660
                    | 535
                    | 567
                    | 599
                    | 631
                    | 663
                    | 695
                    | 727
                    | 759
                    | 983
            );
        if !known {
            return self.vector_memory(instruction);
        }
        if update && (ra == 0 || (load && ra == rt)) {
            return self.interpret();
        }
        let address = self.indexed(ra, rb);
        match extended {
            23 | 55 => self.load_gpr(rt, address, types::I32, false, false),
            87 | 119 => self.load_gpr(rt, address, types::I8, false, false),
            279 | 311 => self.load_gpr(rt, address, types::I16, false, false),
            343 | 375 => self.load_gpr(rt, address, types::I16, true, false),
            341 | 373 => self.load_gpr(rt, address, types::I32, true, false),
            21 | 53 => self.load_gpr(rt, address, types::I64, false, false),
            151 | 183 => self.store_gpr(rt, address, types::I32, false),
            215 | 247 => self.store_gpr(rt, address, types::I8, false),
            407 | 439 => self.store_gpr(rt, address, types::I16, false),
            149 | 181 => self.store_gpr(rt, address, types::I64, false),
            534 => self.load_gpr(rt, address, types::I32, false, true),
            790 => self.load_gpr(rt, address, types::I16, false, true),
            532 => self.load_gpr(rt, address, types::I64, false, true),
            662 => self.store_gpr(rt, address, types::I32, true),
            918 => self.store_gpr(rt, address, types::I16, true),
            660 => self.store_gpr(rt, address, types::I64, true),
            535 | 567 => self.load_fpr(rt, address, true),
            599 | 631 => self.load_fpr(rt, address, false),
            663 | 695 => self.store_fpr(rt, address, true),
            727 | 759 => self.store_fpr(rt, address, false),
            _ => {
                // stfiwx: the low word of the register, unconverted.
                let value = self.fpr(rt);
                self.access(address, true, |this, host| {
                    let bits = this.cast(types::I64, value);
                    let low = this.b.ins().ireduce(types::I32, bits);
                    let low = this.b.ins().bswap(low);
                    this.b.ins().store(this.guest, low, host, 0);
                });
            }
        }
        if update {
            self.set_gpr(ra, address);
        }
        false
    }

    // --- floating point -----------------------------------------------------------------------

    fn multiply_add(&mut self, a: Value, c: Value, b: Value) -> Value {
        if self.has_fma {
            self.b.ins().fma(a, c, b)
        } else {
            let product = self.b.ins().fmul(a, c);
            self.b.ins().fadd(product, b)
        }
    }

    fn float_instruction(&mut self, instruction: u32) -> bool {
        let single = instruction >> 26 == 59;
        let frt = ((instruction >> 21) & 0x1F) as usize;
        let fra = ((instruction >> 16) & 0x1F) as usize;
        let frb = ((instruction >> 11) & 0x1F) as usize;
        let frc = ((instruction >> 6) & 0x1F) as usize;
        let long = (instruction >> 1) & 0x3FF;
        let short = long & 0x1F;
        if !single && matches!(long, 0 | 32) {
            let (a, b) = (self.fpr(fra), self.fpr(frb));
            self.set_condition(frt >> 2, Condition::Float { a, b });
            return false;
        }
        // CR1 comes from the status bits, which only the interpreter maintains.
        if instruction & 1 != 0 {
            return self.interpret();
        }
        let arithmetic = match short {
            18 | 20 | 21 | 25 | 28..=31 | 22 | 24 | 26 => true,
            23 => !single,
            _ => false,
        };
        if arithmetic {
            let b = self.fpr(frb);
            let value = match short {
                18 | 20 | 21 => {
                    let a = self.fpr(fra);
                    match short {
                        18 => self.b.ins().fdiv(a, b),
                        20 => self.b.ins().fsub(a, b),
                        _ => self.b.ins().fadd(a, b),
                    }
                }
                25 => {
                    let (a, c) = (self.fpr(fra), self.fpr(frc));
                    self.b.ins().fmul(a, c)
                }
                22 => self.b.ins().sqrt(b),
                24 | 26 => {
                    let one = self.b.ins().f64const(1.0);
                    let divisor = if short == 26 { self.b.ins().sqrt(b) } else { b };
                    self.b.ins().fdiv(one, divisor)
                }
                23 => {
                    let (a, c) = (self.fpr(fra), self.fpr(frc));
                    let none = self.b.ins().f64const(0.0);
                    let positive = self.b.ins().fcmp(FloatCC::GreaterThanOrEqual, a, none);
                    self.b.ins().select(positive, c, b)
                }
                _ => {
                    let (a, c) = (self.fpr(fra), self.fpr(frc));
                    let addend = if matches!(short, 28 | 30) {
                        self.b.ins().fneg(b)
                    } else {
                        b
                    };
                    let value = self.multiply_add(a, c, addend);
                    if short >= 30 {
                        self.b.ins().fneg(value)
                    } else {
                        value
                    }
                }
            };
            let value = if (single || short == 24) && short != 23 {
                let narrow = self.b.ins().fdemote(types::F32, value);
                self.b.ins().fpromote(types::F64, narrow)
            } else {
                value
            };
            self.set_fpr(frt, value);
            return false;
        }
        if single {
            return self.interpret();
        }
        let b = self.fpr(frb);
        let value = match long {
            72 => b,
            40 => self.b.ins().fneg(b),
            264 => self.b.ins().fabs(b),
            136 => {
                let positive = self.b.ins().fabs(b);
                self.b.ins().fneg(positive)
            }
            12 => {
                let narrow = self.b.ins().fdemote(types::F32, b);
                self.b.ins().fpromote(types::F64, narrow)
            }
            14 | 15 | 814 | 815 => {
                let rounded = if matches!(long, 14 | 814) {
                    self.b.ins().nearest(b)
                } else {
                    b
                };
                let word = long < 100;
                let (ty, invalid) = if word {
                    (types::I32, i64::from(i32::MIN))
                } else {
                    (types::I64, i64::MIN)
                };
                let integer = self.b.ins().fcvt_to_sint_sat(ty, rounded);
                let unordered = self.b.ins().fcmp(FloatCC::Unordered, b, b);
                let invalid = self.constant(ty, invalid);
                let mut integer = self.b.ins().select(unordered, invalid, integer);
                if word {
                    integer = self.b.ins().sextend(types::I64, integer);
                }
                let value = self.cast(types::F64, integer);
                if !word {
                    self.rounded.insert(value, rounded);
                }
                value
            }
            846 => {
                let integer = self.cast(types::I64, b);
                let converted = self.b.ins().fcvt_from_sint(types::F64, integer);
                // Rounding by way of an integer, as mathematical functions do: the detour gives
                // what went into it, without a fraction or the sign of zero, unless it was too
                // large. The select is a branch, so nothing waits for the conversions.
                if let Some(rounded) = self.rounded.get(&b).copied() {
                    let whole = self.b.ins().trunc(rounded);
                    let none = self.b.ins().f64const(0.0);
                    let whole = self.b.ins().fadd(whole, none);
                    let size = self.b.ins().fabs(rounded);
                    let limit = self.b.ins().f64const(9_223_372_036_854_775_808.0);
                    let fits = self.b.ins().fcmp(FloatCC::LessThan, size, limit);
                    self.b.ins().select(fits, whole, converted)
                } else {
                    converted
                }
            }
            _ => return self.interpret(),
        };
        self.set_fpr(frt, value);
        false
    }

    // --- vectors ------------------------------------------------------------------------------

    fn load_vector(&mut self, vd: usize, address: Value) {
        let aligned = self.b.ins().band_imm(address, 0xFFFF_FFF0);
        let value = self.access(aligned, false, |this, host| {
            this.b.ins().load(types::I8X16, this.guest, host, 0)
        });
        self.set_vector(vd, value);
    }

    /// Bytes 0..16 plus the low four bits of the address.
    fn shifted_bytes(&mut self, address: Value) -> Value {
        let shift = self.b.ins().band_imm(address, 0xF);
        let shift = self.b.ins().ireduce(types::I8, shift);
        let shift = self.b.ins().splat(types::I8X16, shift);
        let bytes: Vec<u8> = (0..16).collect();
        let bytes = self.b.func.dfg.constants.insert(bytes.into());
        let bytes = self.b.ins().vconst(types::I8X16, bytes);
        self.b.ins().iadd(bytes, shift)
    }

    fn splat_byte(&mut self, value: u8) -> Value {
        let constant = self.b.func.dfg.constants.insert(vec![value; 16].into());
        self.b.ins().vconst(types::I8X16, constant)
    }

    /// lvsl/lvsr/lvx/lvlx/lvrx/stvx/stvewx on register `vd`; `selector` as in the classic
    /// extended opcode.
    fn vector_access(&mut self, selector: u32, vd: usize, ra: usize, rb: usize) -> bool {
        match selector {
            6 | 38 => {
                let address = self.indexed(ra, rb);
                let mut value = self.shifted_bytes(address);
                if selector == 38 {
                    // 16 - shift + index = 16 + 2 * index - (shift + index)
                    let bytes: Vec<u8> = (0..16).map(|index| 16 + 2 * index).collect();
                    let bytes = self.b.func.dfg.constants.insert(bytes.into());
                    let bytes = self.b.ins().vconst(types::I8X16, bytes);
                    value = self.b.ins().isub(bytes, value);
                }
                self.set_vector(vd, value);
            }
            7 | 39 | 71 | 103 | 359 => {
                let address = self.indexed(ra, rb);
                self.load_vector(vd, address);
            }
            519 | 775 | 551 | 807 => {
                let left = matches!(selector, 519 | 775);
                let address = self.indexed(ra, rb);
                let aligned = self.b.ins().band_imm(address, 0xFFFF_FFF0);
                let value = self.access(aligned, false, |this, host| {
                    let line = this.b.ins().load(types::I8X16, this.guest, host, 0);
                    let mut lanes = this.shifted_bytes(address);
                    if !left {
                        let sixteen = this.splat_byte(16);
                        lanes = this.b.ins().isub(lanes, sixteen);
                    }
                    this.b.ins().swizzle(line, lanes)
                });
                self.set_vector(vd, value);
            }
            231 | 487 => {
                let address = self.indexed(ra, rb);
                let aligned = self.b.ins().band_imm(address, 0xFFFF_FFF0);
                let value = self.vector(vd);
                self.access(aligned, true, |this, host| {
                    this.b.ins().store(this.guest, value, host, 0);
                });
            }
            647 | 903 | 679 | 935 => {
                // The part of the register on this side of the address; the rest of the line
                // keeps its bytes.
                let left = matches!(selector, 647 | 903);
                let address = self.indexed(ra, rb);
                let aligned = self.b.ins().band_imm(address, 0xFFFF_FFF0);
                let value = self.vector(vd);
                self.access(aligned, true, |this, host| {
                    let zero = this.b.ins().iconst(types::I64, 0);
                    let bytes = this.shifted_bytes(zero);
                    let offset = this.b.ins().band_imm(address, 0xF);
                    let offset = this.b.ins().ireduce(types::I8, offset);
                    let offset = this.b.ins().splat(types::I8X16, offset);
                    let mut lanes = this.b.ins().isub(bytes, offset);
                    if !left {
                        let sixteen = this.splat_byte(16);
                        lanes = this.b.ins().iadd(lanes, sixteen);
                    }
                    let code = if left {
                        IntCC::SignedGreaterThanOrEqual
                    } else {
                        IntCC::SignedLessThan
                    };
                    let mask = this.b.ins().icmp(code, bytes, offset);
                    let new = this.b.ins().swizzle(value, lanes);
                    let old = this.b.ins().load(types::I8X16, this.guest, host, 0);
                    let line = this.b.ins().bitselect(mask, new, old);
                    this.b.ins().store(this.guest, line, host, 0);
                });
            }
            199 => {
                let address = self.indexed(ra, rb);
                let aligned = self.b.ins().band_imm(address, 0xFFFF_FFFC);
                let value = self.vector(vd);
                self.store_state(value, Self::vr_offset(vd));
                let state = self.state;
                self.access(aligned, true, |this, host| {
                    let lane = this.b.ins().band_imm(address, 0xC);
                    let source = this.b.ins().iadd(state, lane);
                    let word = this.b.ins().load(
                        types::I32,
                        this.host,
                        source,
                        Self::vr_offset(vd) as i32 - STATE_ORIGIN,
                    );
                    this.b.ins().store(this.guest, word, host, 0);
                });
            }
            _ => return self.interpret(),
        }
        false
    }

    fn vector_memory(&mut self, instruction: u32) -> bool {
        self.vector_access(
            (instruction >> 1) & 0x3FF,
            ((instruction >> 21) & 0x1F) as usize,
            ((instruction >> 16) & 0x1F) as usize,
            ((instruction >> 11) & 0x1F) as usize,
        )
    }

    fn permute(&mut self, a: Value, b: Value, control: Value) -> Value {
        let mask = self.splat_byte(0x1F);
        let lanes = self.b.ins().band(control, mask);
        let sixteen = self.splat_byte(16);
        let upper = self.b.ins().isub(lanes, sixteen);
        // Out-of-range lanes give zero, so each half contributes only its own bytes.
        let from_a = self.b.ins().swizzle(a, lanes);
        let from_b = self.b.ins().swizzle(b, upper);
        self.b.ins().bor(from_a, from_b)
    }

    fn shift_double(&mut self, vd: usize, va: usize, vb: usize, shift: u32) {
        let lanes = std::array::from_fn(|index| index as u8 + shift as u8);
        self.rearrange(vd, va, vb, lanes);
    }

    fn splat_word(&mut self, vd: usize, vb: usize, lane: u32) {
        let lanes = std::array::from_fn(|index| ((lane & 3) * 4) as u8 + (index as u8 & 3));
        self.rearrange(vd, vb, vb, lanes);
    }

    fn splat_immediate(&mut self, vd: usize, immediate: u32) {
        let value = (immediate << 27) as i32 >> 27;
        let word = self.constant(types::I32, i64::from(value));
        let value = self.b.ins().splat(types::I32X4, word);
        self.set_words(vd, value);
    }

    fn merge(&mut self, vd: usize, va: usize, vb: usize, width: u8, high: bool) {
        let lanes = std::array::from_fn(|index| {
            let index = index as u8;
            let element = index / width;
            element / 2 * width
                + index % width
                + if high { 0 } else { 8 }
                + if element % 2 == 1 { 16 } else { 0 }
        });
        self.rearrange(vd, va, vb, lanes);
    }

    fn bitwise(
        &mut self,
        vd: usize,
        va: usize,
        vb: usize,
        operation: impl FnOnce(&mut Self, Value, Value) -> Value,
    ) {
        let native = |this: &Self, register: usize| this.cache.vr[register].words.is_some();
        if native(self, va) || native(self, vb) {
            let (a, b) = (self.words(va), self.words(vb));
            let value = operation(self, a, b);
            self.set_words(vd, value);
        } else {
            let (a, b) = (self.vector(va), self.vector(vb));
            let value = operation(self, a, b);
            self.set_vector(vd, value);
        }
    }

    /// Sets CR6 from a comparison mask (I32X4).
    fn record_vector(&mut self, mask: Value) {
        let all = self.b.ins().vall_true(mask);
        let any = self.b.ins().vany_true(mask);
        let none = self.b.ins().bxor_imm(any, 1);
        let all = self.b.ins().ishl_imm(all, 3);
        let none = self.b.ins().ishl_imm(none, 1);
        let value = self.b.ins().bor(all, none);
        self.set_condition(6, Condition::Byte(value));
    }

    fn float_extreme(&mut self, vd: usize, va: usize, vb: usize, maximum: bool) {
        let (a, b) = (self.floats(va), self.floats(vb));
        let value = if maximum {
            self.b.ins().fmax(a, b)
        } else {
            self.b.ins().fmin(a, b)
        };
        self.set_words(vd, value);
    }

    /// vupkhsh/vupklsh: four halfwords, sign-extended.
    fn unpack_halfwords(&mut self, vd: usize, vb: usize, high: bool) {
        let b = self.vector(vb);
        let zero = self.splat_byte(0);
        let first = if high { 0 } else { 8 };
        let lanes = std::array::from_fn(|index| {
            let halfword = first + index as u8 / 4 * 2;
            [16, 16, halfword + 1, halfword][index % 4]
        });
        let value = self.shuffle(b, zero, lanes);
        let value = self.cast(types::I32X4, value);
        let value = self.b.ins().sshr_imm(value, 16);
        self.set_words(vd, value);
    }

    /// vsl/vsr: the whole register by up to seven bits.
    fn shift_bits(&mut self, vd: usize, va: usize, vb: usize, left: bool) {
        let (a, b) = (self.vector(va), self.vector(vb));
        let count = self.b.ins().extractlane(b, 15);
        let count = self.b.ins().uextend(types::I32, count);
        let count = self.b.ins().band_imm(count, 7);
        let rest = self.b.ins().bxor_imm(count, 7);
        let one = self.b.ins().iconst(types::I32, 1);
        let zero = self.splat_byte(0);
        let value = if left {
            let next = std::array::from_fn(|index| index as u8 + 1);
            let next = self.shuffle(a, zero, next);
            let carried = self.b.ins().ushr(next, rest);
            let carried = self.b.ins().ushr(carried, one);
            let shifted = self.b.ins().ishl(a, count);
            self.b.ins().bor(shifted, carried)
        } else {
            let previous =
                std::array::from_fn(|index| if index == 0 { 16 } else { index as u8 - 1 });
            let previous = self.shuffle(a, zero, previous);
            let carried = self.b.ins().ishl(previous, rest);
            let carried = self.b.ins().ishl(carried, one);
            let shifted = self.b.ins().ushr(a, count);
            self.b.ins().bor(shifted, carried)
        };
        self.set_vector(vd, value);
    }

    fn compare_floats(&mut self, vd: usize, va: usize, vb: usize, code: FloatCC, record: bool) {
        let (a, b) = (self.floats(va), self.floats(vb));
        let mask = self.b.ins().fcmp(code, a, b);
        self.set_words(vd, mask);
        if record {
            self.record_vector(mask);
        }
    }

    fn compare_words(&mut self, vd: usize, va: usize, vb: usize, code: IntCC, record: bool) {
        let (a, b) = (self.words(va), self.words(vb));
        let mask = self.b.ins().icmp(code, a, b);
        self.set_words(vd, mask);
        if record {
            self.record_vector(mask);
        }
    }

    fn scale(&mut self, exponent: i32) -> Value {
        let factor = self.b.ins().f32const(2.0_f32.powi(exponent));
        self.b.ins().splat(types::F32X4, factor)
    }

    fn integer_to_float(&mut self, vd: usize, vb: usize, scale: u32, signed: bool) {
        let words = self.words(vb);
        let mut value = if signed {
            self.b.ins().fcvt_from_sint(types::F32X4, words)
        } else {
            self.b.ins().fcvt_from_uint(types::F32X4, words)
        };
        if scale != 0 {
            let factor = self.scale(-(scale as i32));
            value = self.b.ins().fmul(value, factor);
        }
        self.set_words(vd, value);
    }

    fn float_to_integer(&mut self, vd: usize, vb: usize, scale: u32, signed: bool) {
        let mut value = self.floats(vb);
        if scale != 0 {
            let factor = self.scale(scale as i32);
            value = self.b.ins().fmul(value, factor);
        }
        let value = if signed {
            self.b.ins().fcvt_to_sint_sat(types::I32X4, value)
        } else {
            self.b.ins().fcvt_to_uint_sat(types::I32X4, value)
        };
        self.set_words(vd, value);
    }

    fn reciprocal(&mut self, vd: usize, vb: usize, square_root: bool) {
        let mut value = self.floats(vb);
        if square_root {
            value = self.b.ins().sqrt(value);
        }
        let one = self.scale(0);
        let value = self.b.ins().fdiv(one, value);
        self.set_words(vd, value);
    }

    fn round(&mut self, vd: usize, vb: usize, kind: u32) {
        let b = self.floats(vb);
        let value = match kind {
            0 => self.b.ins().nearest(b),
            1 => self.b.ins().trunc(b),
            2 => self.b.ins().ceil(b),
            _ => self.b.ins().floor(b),
        };
        self.set_words(vd, value);
    }

    /// `a * c + b`, or its fused negative-subtract form `-(a * c - b)`.
    fn vector_multiply_add(&mut self, vd: usize, va: usize, vc: usize, vb: usize, negate: bool) {
        let (a, c, b) = (self.floats(va), self.floats(vc), self.floats(vb));
        let value = if negate {
            let addend = self.b.ins().fneg(b);
            let difference = self.multiply_add(a, c, addend);
            self.b.ins().fneg(difference)
        } else {
            self.multiply_add(a, c, b)
        };
        self.set_words(vd, value);
    }

    /// Adds up in double precision; a finite sum too large for a single gives a NaN, not an
    /// infinity (see `narrow_dot_product`).
    fn dot_product(&mut self, vd: usize, va: usize, vb: usize, lanes: u8) {
        let (a, b) = (self.floats(va), self.floats(vb));
        let products: Vec<Value> = (0..lanes)
            .map(|lane| {
                let a = self.b.ins().extractlane(a, lane);
                let b = self.b.ins().extractlane(b, lane);
                let a = self.b.ins().fpromote(types::F64, a);
                let b = self.b.ins().fpromote(types::F64, b);
                self.b.ins().fmul(a, b)
            })
            .collect();
        let even = self.b.ins().fadd(products[0], products[2]);
        let odd = match products.get(3) {
            Some(last) => self.b.ins().fadd(products[1], *last),
            None => products[1],
        };
        let sum = self.b.ins().fadd(even, odd);
        let narrow = self.b.ins().fdemote(types::F32, sum);
        let size = self.b.ins().fabs(sum);
        let infinity = self.b.ins().f64const(f64::INFINITY);
        let was_finite = self.b.ins().fcmp(FloatCC::LessThan, size, infinity);
        let size = self.b.ins().fabs(narrow);
        let infinity = self.b.ins().f32const(f32::INFINITY);
        let is_infinite = self.b.ins().fcmp(FloatCC::Equal, size, infinity);
        let overflow = self.b.ins().band(was_finite, is_infinite);
        let not_a_number = self.b.ins().f32const(f32::from_bits(0x7FC0_0000));
        let value = self.b.ins().select(overflow, not_a_number, narrow);
        let value = self.b.ins().splat(types::F32X4, value);
        self.set_words(vd, value);
    }

    /// Per-word shifts: 0 = left, 1 = logical right, 2 = arithmetic right, 3 = rotate left.
    fn shift_words(&mut self, vd: usize, va: usize, vb: usize, kind: u32) {
        let (a, b) = (self.words(va), self.words(vb));
        let mut value = a;
        for lane in 0..4 {
            let source = self.b.ins().extractlane(a, lane);
            // Host 32-bit shifts use the low five bits, like the guest.
            let amount = self.b.ins().extractlane(b, lane);
            let shifted = match kind {
                0 => self.b.ins().ishl(source, amount),
                1 => self.b.ins().ushr(source, amount),
                3 => self.b.ins().rotl(source, amount),
                _ => self.b.ins().sshr(source, amount),
            };
            value = self.b.ins().insertlane(value, shifted, lane);
        }
        self.set_words(vd, value);
    }

    fn vector_instruction(&mut self, instruction: u32) -> bool {
        match instruction >> 26 {
            4 if instruction & 0x10 != 0 => self.vsldoi128(instruction),
            4 if instruction & 0x33 == 3 => self.extended_memory(instruction),
            4 => self.classic_vector(instruction),
            5 => self.vmx128_op5(instruction),
            _ => self.vmx128_op6(instruction),
        }
    }

    /// The VMX128 load/store forms.
    fn extended_memory(&mut self, instruction: u32) -> bool {
        let vd = ((instruction >> 21) & 0x1F) | ((instruction & 0xC) << 3);
        let selector = match instruction & 0x7F3 {
            0x003 => 6,
            0x043 => 38,
            0x083 => 71,
            0x0C3 | 0x2C3 => 103,
            0x183 => 199,
            0x1C3 | 0x3C3 => 231,
            0x403 | 0x603 => 519,
            0x443 | 0x643 => 551,
            0x503 | 0x703 => 647,
            0x543 | 0x743 => 679,
            _ => return self.interpret(),
        };
        self.vector_access(
            selector,
            vd as usize,
            ((instruction >> 16) & 0x1F) as usize,
            ((instruction >> 11) & 0x1F) as usize,
        )
    }

    fn vsldoi128(&mut self, instruction: u32) -> bool {
        let (vd, va, vb) = vmx128_registers(instruction);
        self.shift_double(vd, va, vb, (instruction >> 6) & 0xF);
        false
    }

    fn classic_vector(&mut self, instruction: u32) -> bool {
        let vd = ((instruction >> 21) & 0x1F) as usize;
        let va = ((instruction >> 16) & 0x1F) as usize;
        let vb = ((instruction >> 11) & 0x1F) as usize;
        let vc = ((instruction >> 6) & 0x1F) as usize;
        match instruction & 0x3F {
            42 => {
                let b = self.vector(vb);
                let c = self.vector(vc);
                let a = self.vector(va);
                let value = self.b.ins().bitselect(c, b, a);
                self.set_vector(vd, value);
                return false;
            }
            43 => {
                let (a, b, c) = (self.vector(va), self.vector(vb), self.vector(vc));
                let value = self.permute(a, b, c);
                self.set_vector(vd, value);
                return false;
            }
            44 => {
                self.shift_double(vd, va, vb, vc as u32 & 0xF);
                return false;
            }
            46 | 47 => {
                self.vector_multiply_add(vd, va, vc, vb, instruction & 1 != 0);
                return false;
            }
            _ => {}
        }
        if self.small_lanes(instruction) {
            return false;
        }
        let extended = instruction & 0x7FF;
        let record = instruction & (1 << 10) != 0;
        match extended & 0x3FF {
            134 => self.compare_words(vd, va, vb, IntCC::Equal, record),
            646 => self.compare_words(vd, va, vb, IntCC::UnsignedGreaterThan, record),
            902 => self.compare_words(vd, va, vb, IntCC::SignedGreaterThan, record),
            198 => self.compare_floats(vd, va, vb, FloatCC::Equal, record),
            454 => self.compare_floats(vd, va, vb, FloatCC::GreaterThanOrEqual, record),
            710 => self.compare_floats(vd, va, vb, FloatCC::GreaterThan, record),
            _ => match extended {
                10 | 74 => {
                    let (a, b) = (self.floats(va), self.floats(vb));
                    let value = if extended == 10 {
                        self.b.ins().fadd(a, b)
                    } else {
                        self.b.ins().fsub(a, b)
                    };
                    self.set_words(vd, value);
                }
                128 | 1152 => {
                    let (a, b) = (self.words(va), self.words(vb));
                    let value = if extended == 128 {
                        self.b.ins().iadd(a, b)
                    } else {
                        self.b.ins().isub(a, b)
                    };
                    self.set_words(vd, value);
                }
                1028 => self.bitwise(vd, va, vb, |t, a, b| t.b.ins().band(a, b)),
                1092 => self.bitwise(vd, va, vb, |t, a, b| t.b.ins().band_not(a, b)),
                1156 => self.bitwise(vd, va, vb, |t, a, b| t.b.ins().bor(a, b)),
                1220 => self.bitwise(vd, va, vb, |t, a, b| t.b.ins().bxor(a, b)),
                1284 => self.bitwise(vd, va, vb, |t, a, b| {
                    let any = t.b.ins().bor(a, b);
                    t.b.ins().bnot(any)
                }),
                12 | 76 | 140 | 268 | 332 | 396 => {
                    let width = 1 << ((extended >> 6) & 3);
                    self.merge(vd, va, vb, width, extended < 256);
                }
                524 | 588 => {
                    let width = if extended == 524 { 1 } else { 2 };
                    let element = (va as u8 & (16 / width - 1)) * width;
                    let lanes = std::array::from_fn(|index| element + index as u8 % width);
                    self.rearrange(vd, vb, vb, lanes);
                }
                652 => self.splat_word(vd, vb, va as u32),
                908 => self.splat_immediate(vd, va as u32),
                780 => {
                    let value = self.splat_byte((((va as u8) << 3) as i8 >> 3) as u8);
                    self.set_vector(vd, value);
                }
                388 => self.shift_words(vd, va, vb, 0),
                644 => self.shift_words(vd, va, vb, 1),
                900 => self.shift_words(vd, va, vb, 2),
                266 => self.reciprocal(vd, vb, false),
                330 => self.reciprocal(vd, vb, true),
                522 | 586 | 650 | 714 => self.round(vd, vb, (extended - 522) >> 6),
                778 => self.integer_to_float(vd, vb, va as u32, false),
                842 => self.integer_to_float(vd, vb, va as u32, true),
                1034 => self.float_extreme(vd, va, vb, true),
                1098 => self.float_extreme(vd, va, vb, false),
                590 => self.unpack_halfwords(vd, vb, true),
                718 => self.unpack_halfwords(vd, vb, false),
                452 => self.shift_bits(vd, va, vb, true),
                708 => self.shift_bits(vd, va, vb, false),
                906 => self.float_to_integer(vd, vb, va as u32, false),
                970 => self.float_to_integer(vd, vb, va as u32, true),
                _ => return self.interpret(),
            },
        }
        false
    }

    fn vmx128_op5(&mut self, instruction: u32) -> bool {
        let (vd, va, vb) = vmx128_registers(instruction);
        if instruction & 0x210 == 0 {
            // vperm128
            let control = ((instruction >> 6) & 7) as usize;
            let (a, b, c) = (self.vector(va), self.vector(vb), self.vector(control));
            let value = self.permute(a, b, c);
            self.set_vector(vd, value);
            return false;
        }
        match instruction & 0x3D0 {
            0x010 | 0x050 | 0x090 => {
                let (a, b) = (self.floats(va), self.floats(vb));
                let value = match instruction & 0x3D0 {
                    0x010 => self.b.ins().fadd(a, b),
                    0x050 => self.b.ins().fsub(a, b),
                    _ => self.b.ins().fmul(a, b),
                };
                self.set_words(vd, value);
            }
            0x0D0 => self.vector_multiply_add(vd, va, vb, vd, false),
            0x110 => self.vector_multiply_add(vd, va, vd, vb, false),
            0x150 => self.vector_multiply_add(vd, va, vb, vd, true),
            0x190 => self.dot_product(vd, va, vb, 3),
            0x1D0 => self.dot_product(vd, va, vb, 4),
            0x210 => self.bitwise(vd, va, vb, |t, a, b| t.b.ins().band(a, b)),
            0x250 => self.bitwise(vd, va, vb, |t, a, b| t.b.ins().band_not(a, b)),
            0x290 => self.bitwise(vd, va, vb, |t, a, b| {
                let any = t.b.ins().bor(a, b);
                t.b.ins().bnot(any)
            }),
            0x2D0 => self.bitwise(vd, va, vb, |t, a, b| t.b.ins().bor(a, b)),
            0x310 => self.bitwise(vd, va, vb, |t, a, b| t.b.ins().bxor(a, b)),
            0x350 => {
                let mask = self.vector(vd);
                let (a, b) = (self.vector(va), self.vector(vb));
                let value = self.b.ins().bitselect(mask, b, a);
                self.set_vector(vd, value);
            }
            _ if self.small_lanes_128(instruction) => {}
            _ => return self.interpret(),
        }
        false
    }

    fn vmx128_op6(&mut self, instruction: u32) -> bool {
        let (vd, va, vb) = vmx128_registers(instruction);
        let immediate = (instruction >> 16) & 0x1F;
        // Unary forms use the VA field as an immediate.
        match instruction & 0x7F0 {
            0x230 => {
                self.float_to_integer(vd, vb, immediate, true);
                return false;
            }
            0x270 => {
                self.float_to_integer(vd, vb, immediate, false);
                return false;
            }
            0x2B0 => {
                self.integer_to_float(vd, vb, immediate, true);
                return false;
            }
            0x2F0 => {
                self.integer_to_float(vd, vb, immediate, false);
                return false;
            }
            0x330 => {
                self.round(vd, vb, 3);
                return false;
            }
            0x370 => {
                self.round(vd, vb, 0);
                return false;
            }
            0x3B0 => {
                self.round(vd, vb, 2);
                return false;
            }
            0x3F0 => {
                self.round(vd, vb, 1);
                return false;
            }
            0x630 => {
                self.reciprocal(vd, vb, false);
                return false;
            }
            0x670 => {
                self.reciprocal(vd, vb, true);
                return false;
            }
            0x730 => {
                self.splat_word(vd, vb, immediate);
                return false;
            }
            0x770 => {
                self.splat_immediate(vd, immediate);
                return false;
            }
            0x7F0 => {
                return if self.unpack_d3d(vd, vb, immediate >> 2) {
                    false
                } else {
                    self.interpret()
                };
            }
            _ => {}
        }
        if instruction & 0x630 == 0x210 {
            // vpermwi128
            let order = immediate | ((instruction >> 6) & 7) << 5;
            let lanes = std::array::from_fn(|index| {
                let word = (order >> (6 - 2 * (index as u32 / 4))) & 3;
                (word * 4) as u8 + (index as u8 & 3)
            });
            self.rearrange(vd, vb, vb, lanes);
            return false;
        }
        if instruction & 0x730 == 0x710 {
            // vrlimi128: VB rotated left by whole words, blended into VD.
            let rotate = (instruction >> 6) & 3;
            let (d, b) = (self.vector(vd), self.vector(vb));
            let lanes = std::array::from_fn(|index| {
                let word = index as u32 / 4;
                let byte = index as u8 & 3;
                if immediate & (8 >> word) != 0 {
                    ((word + rotate) & 3) as u8 * 4 + byte
                } else {
                    16 + index as u8
                }
            });
            let value = self.shuffle(b, d, lanes);
            self.set_vector(vd, value);
            return false;
        }
        let record = instruction & 0x40 != 0;
        match instruction & 0x390 {
            0x000 => self.compare_floats(vd, va, vb, FloatCC::Equal, record),
            0x080 => self.compare_floats(vd, va, vb, FloatCC::GreaterThanOrEqual, record),
            0x100 => self.compare_floats(vd, va, vb, FloatCC::GreaterThan, record),
            0x200 => self.compare_words(vd, va, vb, IntCC::Equal, record),
            _ => match instruction & 0x3D0 {
                0x0D0 => self.shift_words(vd, va, vb, 0),
                0x150 => self.shift_words(vd, va, vb, 2),
                0x1D0 => self.shift_words(vd, va, vb, 1),
                0x280 => self.float_extreme(vd, va, vb, true),
                0x2C0 => self.float_extreme(vd, va, vb, false),
                0x300 => self.merge(vd, va, vb, 4, true),
                0x340 => self.merge(vd, va, vb, 4, false),
                _ => return self.interpret(),
            },
        }
        false
    }
}

/// The interpreter and memory behind [`JitRun::context`] in [`Jit::execute`].
struct Stepper<'a, M> {
    interpreter: *mut PpcInterpreter,
    memory: &'a mut M,
    arena: &'a GuestArena,
    /// Time base at the start and the budget of the current run.
    time_base: u64,
    budget: i64,
    error: Option<PpcError>,
    #[cfg(test)]
    interpreted: &'a AtomicU64,
}

fn stats_wanted() -> bool {
    static WANTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *WANTED.get_or_init(|| std::env::var_os("XENIA_JIT_STATS").is_some())
}

/// Interpreted instructions by primary opcode and low 11 bits (statistics only).
static INTERPRETED: [AtomicU64; 64 << 11] = [const { AtomicU64::new(0) }; 64 << 11];
/// Instructions interpreted because their region was not compiled yet.
static COLD: AtomicU64 = AtomicU64::new(0);

/// Interpreted instructions by address, with the instruction, for the statistics.
static INTERPRETED_AT: std::sync::Mutex<BTreeMap<u32, (u64, u32)>> =
    std::sync::Mutex::new(BTreeMap::new());

unsafe extern "C" fn step<M>(run: *mut JitRun, pc: u32, budget: i64) -> u32
where
    M: GuestMemoryAccess,
    M::Error: Into<PpcError>,
{
    // SAFETY: `execute` built this context for exactly this function. The recompiled code that
    // called us touches the interpreter only through the state pointer, and not during the call.
    let (stepper, interpreter) = unsafe {
        let stepper = &mut *(*run).context.cast::<Stepper<'_, M>>();
        let interpreter = &mut *stepper.interpreter;
        (stepper, interpreter)
    };
    #[cfg(test)]
    stepper.interpreted.fetch_add(1, Ordering::Relaxed);
    interpreter.state.pc = pc;
    interpreter.set_time_base(
        stepper
            .time_base
            .wrapping_add((stepper.budget - budget).max(0) as u64),
    );
    stepper.memory.set_instruction_pc(pc);
    crate::kernel::trace_pc_hit(0, interpreter);
    let instruction = match stepper.memory.flat_memory() {
        Some(flat) => flat.fetch(pc),
        None => stepper.memory.read_u32_be(crate::GuestAddress(pc)).ok(),
    };
    if stats_wanted() {
        if let Some(instruction) = instruction {
            let index = (instruction >> 26 << 11 | instruction & 0x7FF) as usize;
            INTERPRETED[index].fetch_add(1, Ordering::Relaxed);
            let mut places = INTERPRETED_AT.lock().expect("statistics poisoned");
            let entry = places.entry(pc).or_default();
            *entry = (entry.0 + 1, instruction);
        }
    }
    if let Err(error) = interpreter.step(stepper.memory) {
        stepper.error = Some(error);
        return 1;
    }
    u32::from(
        interpreter.state.pc != pc.wrapping_add(4)
            || !interpreter.plain_execution()
            || stepper.arena.code_dirty(),
    )
}

impl Jit {
    /// Runs the interpreter's thread for about `limit` instructions, or until an instruction
    /// fails, `stop_pc` is reached or the state needs the per-instruction checks of the
    /// interpreter. Returns the completed instructions and the error of the failed one.
    pub fn execute<M>(
        &self,
        interpreter: &mut PpcInterpreter,
        memory: &mut M,
        limit: usize,
        stop_pc: u32,
    ) -> (usize, Option<PpcError>)
    where
        M: GuestMemoryAccess,
        M::Error: Into<PpcError>,
    {
        let arena = Arc::clone(self.arena());
        let mut threshold = CALLS_BEFORE_COMPILING;
        let start = interpreter.time_base_value();
        let limit = limit as i64;
        let mut remaining = limit;
        let mut error = None;
        let mut cold = 0;
        while remaining > 0
            && error.is_none()
            && interpreter.state.pc != stop_pc
            && interpreter.plain_execution()
        {
            let time_base = start.wrapping_add((limit - remaining) as u64);
            interpreter.set_time_base(time_base);
            let interpreter = &raw mut *interpreter;
            let mut stepper = Stepper {
                interpreter,
                memory,
                arena: &arena,
                time_base,
                budget: remaining,
                error: None,
                #[cfg(test)]
                interpreted: &self.interpreted.0,
            };
            let mut run = JitRun {
                step: step::<M>,
                context: (&raw mut stepper).cast(),
            };
            // SAFETY: the interpreter and the stepper outlive the call and are not used
            // otherwise meanwhile; `step::<M>` expects this context.
            let left = unsafe {
                self.run(
                    &raw mut (*interpreter).state,
                    &mut run,
                    remaining,
                    threshold,
                )
            };
            error = stepper.error;
            match left {
                Some(left) => {
                    remaining = left + i64::from(error.is_some());
                    threshold = BRANCHES_BEFORE_COMPILING;
                }
                None => {
                    // Not compiled (yet): the interpreter runs the rest of the basic block.
                    // SAFETY: nothing else refers to the interpreter now.
                    let interpreter = unsafe { &mut *interpreter };
                    loop {
                        let pc = interpreter.state.pc;
                        let instruction = self.memory.fetch(pc).unwrap_or(0);
                        let flow = flow(pc, instruction);
                        memory.set_instruction_pc(pc);
                        error = interpreter.step(memory).err();
                        if error.is_some() {
                            break;
                        }
                        remaining -= 1;
                        cold += 1;
                        if flow != Flow::Next
                            || remaining <= 0
                            || interpreter.state.pc == stop_pc
                            || !interpreter.plain_execution()
                        {
                            // A return leads into code that its own callers get compiled.
                            let calls = match flow {
                                Flow::Call(..) => true,
                                Flow::Indirect(_) => {
                                    instruction & 1 != 0 || instruction >> 1 & 0x3FF == 528
                                }
                                _ => false,
                            };
                            threshold = if calls {
                                CALLS_BEFORE_COMPILING
                            } else {
                                BRANCHES_BEFORE_COMPILING
                            };
                            break;
                        }
                    }
                }
            }
        }
        if cold > 0 {
            COLD.fetch_add(cold, Ordering::Relaxed);
            #[cfg(test)]
            self.interpreted.1.fetch_add(cold, Ordering::Relaxed);
        }
        let done = limit - remaining;
        interpreter.set_time_base(start.wrapping_add(done as u64));
        (done as usize, error)
    }
}

/// VD, VA and VB of the common VMX128 form.
fn vmx128_registers(instruction: u32) -> (usize, usize, usize) {
    let vd = ((instruction >> 21) & 0x1F) | ((instruction & 0xC) << 3);
    let va = ((instruction >> 16) & 0x1F) | (instruction & 0x20) | ((instruction & 0x400) >> 4);
    let vb = ((instruction >> 11) & 0x1F) | ((instruction & 3) << 5);
    (vd as usize, va as usize, vb as usize)
}

#[cfg(all(test, target_arch = "x86_64", target_os = "linux"))]
mod tests {
    use super::*;
    use crate::GuestAddress;
    use crate::address_space::{GuestAddressSpace, MemoryPermissions};

    pub(super) const CODE: u32 = 0x8200_0000;
    const DATA: u32 = 0x1000_0000;

    pub(super) fn machine(code: &[u32]) -> (GuestAddressSpace, Jit, PpcInterpreter) {
        let mut memory = GuestAddressSpace::new();
        for base in [CODE, DATA] {
            memory
                .map(
                    GuestAddress(base),
                    0x1000,
                    MemoryPermissions::READ_WRITE_EXECUTE,
                )
                .unwrap();
        }
        for (index, word) in code.iter().enumerate() {
            memory
                .write_u32_be(GuestAddress(CODE + index as u32 * 4), *word)
                .unwrap();
        }
        let jit = Jit::new(Arc::clone(memory.flat_memory().arena())).unwrap();
        let mut cpu = PpcInterpreter::default();
        cpu.state.msr = crate::cpu::PPC_MSR_FP | crate::cpu::PPC_MSR_VP;
        cpu.state.pc = CODE;
        (memory, jit, cpu)
    }

    #[test]
    fn loops_and_calls_match_the_interpreter() {
        let code = [
            0x3860_0000, // li r3,0
            0x3880_0064, // li r4,100
            0x7C89_03A6, // mtctr r4
            0x4800_0015, // loop: bl add
            0x4200_FFFC, // bdnz loop
            0x9065_0000, // stw r3,0(r5)
            0x80C5_0000, // lwz r6,0(r5)
            0x4400_0002, // sc
            0x3863_0003, // add: addi r3,r3,3
            0x4E80_0020, // blr
        ];
        let (mut memory, jit, mut cpu) = machine(&code);
        cpu.state.gpr[5] = u64::from(DATA);
        let mut reference = cpu.clone();
        let (done, error) = jit.execute(&mut cpu, &mut memory, 100_000, 0);
        assert!(matches!(error, Some(PpcError::SystemCall { .. })));
        assert_eq!(cpu.state.gpr[6], 300);
        let mut steps = 0;
        while reference.step(&mut memory).is_ok() {
            steps += 1;
        }
        assert_eq!(done, steps);
        assert_eq!(cpu.state, reference.state);
    }

    /// A function that is copied to its callers: faults inside it, code after it, and changes to
    /// it must be the same as if it were called.
    #[test]
    fn short_functions_match_the_interpreter() {
        let code = [
            0x3880_0005, // li r4,5
            0x7C89_03A6, // mtctr r4
            0x4800_0019, // loop: bl add
            0x7CE8_02A6, // mflr r7
            0x7C63_3A14, // add r3,r3,r7
            0x4200_FFF4, // bdnz loop
            0x4400_0002, // sc
            0x6000_0000, // nop
            0x3863_0003, // add: addi r3,r3,3
            0x9065_0000, // stw r3,0(r5)
            0x80C5_0000, // lwz r6,0(r5)
            0x4E80_0020, // blr
        ];
        for data in [DATA, 0x3000_0000] {
            let (mut memory, jit, mut cpu) = machine(&code);
            cpu.state.gpr[5] = u64::from(data);
            for addend in [3_u32, 7] {
                memory
                    .write_u32_be(GuestAddress(CODE + 0x20), 0x3863_0000 | addend)
                    .unwrap();
                cpu.state.pc = CODE;
                let mut reference = cpu.clone();
                let (done, error) = jit.execute(&mut cpu, &mut memory, 100_000, 0);
                let mut steps = 0;
                let expected = loop {
                    match reference.step(&mut memory) {
                        Ok(_) => steps += 1,
                        Err(error) => break error,
                    }
                };
                assert_eq!(format!("{error:?}"), format!("{:?}", Some(expected)));
                assert_eq!(done, steps);
                assert_eq!(cpu.state, reference.state);
            }
        }
        // Calls are not left out of the region for a function that is no such leaf.
        let words = |pc: u32| code.get(((pc - CODE) / 4) as usize).copied();
        let region = Region::scan(CODE, words, |_| false).unwrap();
        assert_eq!(region.leaves[&(CODE + 8)].len(), 4);
        assert!(!region.entries.contains(&(CODE + 12)));
        assert!(leaf(CODE + 12, words).is_none());
    }

    /// A loop longer than a region: no region sees it whole, and it must still give way.
    #[test]
    fn a_loop_through_several_regions_ends_with_the_budget() {
        let (mut memory, jit, mut cpu) = machine(&[]);
        let more = MemoryPermissions::READ_WRITE_EXECUTE;
        memory
            .map(GuestAddress(CODE + 0x1000), 0x1000, more)
            .unwrap();
        let length = REGION_LIMIT as u32 + 100;
        for index in 0..length {
            // addi r3,r3,1, and in the end a branch to the start
            let back = 0x4800_0000 | ((length - 1) * 4).wrapping_neg() & 0x03FF_FFFC;
            let word = if index + 1 == length {
                back
            } else {
                0x3863_0001
            };
            memory
                .write_u32_be(GuestAddress(CODE + index * 4), word)
                .unwrap();
        }
        let (done, error) = jit.execute(&mut cpu, &mut memory, 100_000, 0);
        assert!(error.is_none());
        assert!((100_000..110_000).contains(&done));
        assert_eq!(cpu.state.gpr[3] as usize, done - done / length as usize);
        // The second region ends where the first begins.
        assert_eq!(jit.code().instructions, u64::from(length));
    }

    /// Rounding through an integer, which takes a short cut.
    #[test]
    fn rounding_matches_the_interpreter() {
        let x = |xo: u32| 63 << 26 | 1 << 21 | 2 << 11 | xo << 1;
        let numbers = [
            0.0,
            -0.0,
            0.4,
            -0.4,
            0.5,
            -0.5,
            1.5,
            2.5,
            -2.5,
            1e15,
            4503599627370497.5,
            -1e18,
            9223372036854774784.0,
            9223372036854775808.0,
            -9223372036854775808.0,
            1e19,
            -1e19,
            1e300,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            5e-324,
        ];
        for convert in [814, 815, 14, 15] {
            // fctid[z] or fctiw[z] f1,f2; fcfid f3,f1; sc
            let back = 63 << 26 | 3 << 21 | 1 << 11 | 846 << 1;
            let (mut memory, jit, start) = machine(&[x(convert), back, 0x4400_0002]);
            for number in numbers {
                let mut cpu = start.clone();
                cpu.state.fpr[2] = number;
                let mut reference = cpu.clone();
                jit.execute(&mut cpu, &mut memory, 100, 0);
                while reference.step(&mut memory).is_ok() {}
                for register in [1, 3] {
                    let bits = |cpu: &PpcInterpreter| cpu.state.fpr[register].to_bits();
                    assert_eq!(
                        bits(&cpu),
                        bits(&reference),
                        "{convert} {number:e} f{register}"
                    );
                }
            }
        }
    }

    /// Random programs with branches, loops and memory accesses, against the interpreter: what
    /// one block knows about registers and pages must hold in the next.
    #[test]
    fn random_programs_match_the_interpreter() {
        const PROGRAM: u32 = 0x100;
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut random = |limit: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 33) as u32 % limit
        };
        let mut branches_taken = 0;
        for _ in 0..12 {
            let (mut memory, jit, start) = machine(&[]);
            for program in 0..0x1000 / PROGRAM {
                let base = CODE + program * PROGRAM;
                let count = 40;
                let mut code = Vec::new();
                for index in 0..count {
                    // r3..r10 hold values, r11 points to data, r12 counts the loop.
                    let (a, b, c) = (3 + random(8), 3 + random(8), 3 + random(8));
                    let vector = random(4);
                    let word = 4 * random(64);
                    let forward = 4 * (1 + random((count - index).min(9)));
                    code.push(match random(16) {
                        0 => 14 << 26 | a << 21 | b << 16 | random(0x1_0000), // addi
                        1 => 31 << 26 | a << 21 | b << 16 | c << 11 | 266 << 1 | 1, // add.
                        2 => 31 << 26 | a << 21 | b << 16 | c << 11 | 40 << 1, // subf
                        3 => 11 << 26 | random(8) << 23 | a << 16 | random(0x1_0000), // cmpwi
                        4 => 10 << 26 | random(8) << 23 | a << 16 | random(0x1_0000), // cmplwi
                        5 | 6 => 32 << 26 | a << 21 | 11 << 16 | word,        // lwz
                        7 | 8 => 36 << 26 | a << 21 | 11 << 16 | word,        // stw
                        9 => 42 << 26 | a << 21 | 11 << 16 | word,            // lha
                        10 => 38 << 26 | a << 21 | 11 << 16 | (word + random(4)), // stb
                        11 => 31 << 26 | vector << 21 | 11 << 16 | 13 << 11 | 103 << 1, // lvx
                        12 => 31 << 26 | vector << 21 | 11 << 16 | 13 << 11 | 231 << 1, // stvx
                        // bc: on a set or clear condition bit, forward.
                        _ => 16 << 26 | (4 + 8 * random(2)) << 21 | random(32) << 16 | forward,
                    });
                }
                // addic. r12,r12,-1; bne start; sc
                code.push(13 << 26 | 12 << 21 | 12 << 16 | 0xFFFF);
                code.push(16 << 26 | 4 << 21 | 2 << 16 | (0x1_0000 - 4 * (count + 1)));
                code.push(0x4400_0002);
                for (address, word) in (base..).step_by(4).zip(&code) {
                    memory.write_u32_be(GuestAddress(address), *word).unwrap();
                }
                for word in 0..64 {
                    memory
                        .write_u32_be(GuestAddress(DATA + 4 * word), random(u32::MAX))
                        .unwrap();
                }
                let mut cpu = start.clone();
                cpu.state.pc = base;
                for register in &mut cpu.state.gpr[3..11] {
                    *register = u64::from(random(u32::MAX));
                }
                cpu.state.gpr[11] = u64::from(DATA);
                cpu.state.gpr[12] = 3;
                cpu.state.gpr[13] = u64::from(16 * random(4));
                let mut reference = cpu.clone();
                let mut expected = memory.clone();
                let (done, error) = jit.execute(&mut cpu, &mut memory, 10_000, 0);
                let mut steps = 0;
                let mut last = base;
                while reference.step(&mut expected).is_ok() {
                    steps += 1;
                    branches_taken += usize::from(reference.state.pc != last + 4);
                    last = reference.state.pc;
                }
                let place = format!("{code:08X?}");
                assert!(
                    matches!(error, Some(PpcError::SystemCall { .. })),
                    "{place}"
                );
                assert_eq!(jit.interpreted.1.load(Ordering::Relaxed), 0);
                assert_eq!(done, steps, "{place}");
                assert_eq!(cpu.state, reference.state, "{place}");
                let bytes = |memory: &GuestAddressSpace| {
                    memory
                        .read_bytes(GuestAddress(DATA), 0x200)
                        .unwrap()
                        .to_vec()
                };
                assert_eq!(bytes(&memory), bytes(&expected), "{place}");
            }
        }
        assert!(branches_taken > 1000, "{branches_taken}");
    }

    /// Instructions the external vectors do not cover, against the interpreter.
    #[test]
    fn uncovered_instructions_match_the_interpreter() {
        let x = |rt: u32, ra: u32, rb: u32, xo: u32| {
            31 << 26 | rt << 21 | ra << 16 | rb << 11 | xo << 1
        };
        let vx = |xo: u32| 4 << 26 | 1 << 21 | 2 << 16 | 3 << 11 | xo;
        let mut cases = vec![
            vx(452),                                // vsl
            vx(708),                                // vsr
            x(6, 0, 0, 19),                         // mfcr r6
            x(6, 0, 0, 19) | 1 << 20 | 0x20 << 12,  // mfocrf r6,cr2
            x(7, 0, 0, 144) | 0xA5 << 12,           // mtcrf 0xA5,r7
            x(7, 0, 0, 144) | 1 << 20 | 0x01 << 12, // mtocrf cr7,r7
        ];
        for conditions in 0..32 {
            cases.push(x(conditions, 8, 9, 4)); // tw
            for immediate in [0_u32, 5, 0xFFFB] {
                cases.push(3 << 26 | conditions << 21 | 8 << 16 | immediate); // twi
            }
        }
        for xo in [647, 903, 679, 935] {
            cases.push(x(2, 4, 5, xo)); // stvlx, stvlxl, stvrx, stvrxl
        }
        let mut cases: Vec<Vec<u32>> = cases.into_iter().map(|case| vec![case]).collect();
        let (load, load_wide) = (x(6, 0, 4, 20), x(6, 0, 4, 84)); // lwarx, ldarx
        let change = 14 << 26 | 6 << 21 | 6 << 16 | 1; // addi r6,r6,1
        let other = x(7, 0, 4, 151); // stwx r7,0,r4
        for rb in [4, 5] {
            // stwcx., stdcx.: also at another address, and at misaligned ones
            let ra = if rb == 4 { 0 } else { 4 };
            let [store, store_wide] = [150, 214].map(|xo| x(6, ra, rb, xo) | 1);
            cases.extend([
                vec![load, change, store],
                vec![load_wide, change, store_wide],
                vec![load, change, store_wide],
                vec![load, other, store],
                vec![load, store, store],
                vec![store],
                vec![x(6, ra, rb, 20)],
                vec![x(6, ra, rb, 84)],
            ]);
        }
        cases.extend([
            vec![x(6, 0, 0, 83)],                  // mfmsr r6
            vec![x(7, 1, 0, 178), x(6, 0, 0, 83)], // mtmsrd r7,1
        ]);
        let mut trapped = 0;
        for case in cases {
            let code: Vec<u32> = case.iter().copied().chain([0x4400_0002]).collect();
            let (mut memory, jit, start) = machine(&code);
            for variant in 0..16_u32 {
                let mut cpu = start.clone();
                jit.interpreted.0.store(0, Ordering::Relaxed);
                for word in 0..12 {
                    memory
                        .write_u32_be(GuestAddress(DATA + word * 4), 0xC0C1_C2C3 + word)
                        .unwrap();
                }
                cpu.state.gpr[4] = u64::from(DATA + 16);
                cpu.state.gpr[5] = u64::from(variant);
                cpu.state.gpr[7] = 0x1234_5678_9ABC_DEF0 >> variant;
                cpu.state.gpr[8] = [5, 0xFFFF_FFFB, 0, 0x1_0000_0005][variant as usize % 4];
                cpu.state.gpr[9] = [5, 0, 0xFFFF_FFFB, 7][variant as usize / 4];
                for (field, bits) in cpu.state.cr.iter_mut().enumerate() {
                    *bits = ((variant as usize + field * 3) & 0xF) as u8;
                }
                cpu.state.vr[2] = std::array::from_fn(|index| (index as u8 + 1).wrapping_mul(0x1D));
                cpu.state.vr[3] = [variant as u8; 16];
                let mut reference = cpu.clone();
                let mut expected = memory.clone();
                let (done, error) = jit.execute(&mut cpu, &mut memory, 10, 0);
                let mut steps = 0;
                let failure = loop {
                    match reference.step(&mut expected) {
                        Ok(()) => steps += 1,
                        Err(failure) => break failure,
                    }
                };
                let place = format!("{case:08X?}, variant {variant}");
                trapped += usize::from(steps == 0);
                // Only the failing instruction (the trap or the sc) was left to the interpreter.
                assert_eq!(jit.interpreted.1.load(Ordering::Relaxed), 0, "{place}");
                assert_eq!(jit.interpreted.0.load(Ordering::Relaxed), 1, "{place}");
                assert_eq!(done, steps, "{place}");
                assert_eq!(
                    format!("{error:?}"),
                    format!("{:?}", Some(failure)),
                    "{place}"
                );
                assert_eq!(cpu.state, reference.state, "{place}");
                for word in 0..12 {
                    let address = GuestAddress(DATA + word * 4);
                    assert_eq!(
                        memory.read_u32_be(address).unwrap(),
                        expected.read_u32_be(address).unwrap(),
                        "{place}, word {word}"
                    );
                }
            }
        }
        assert!(trapped > 0);
    }

    /// Sums that are infinite, not a number, too large, or a zero with a sign.
    #[test]
    fn dot_products_match_the_interpreter() {
        // vmsum3fp128 and vmsum4fp128 v1, v2, v3; sc
        let code = [0x1422_1990, 0x1482_19D0, 0x4400_0002];
        let values = [
            0.0,
            -0.0,
            1.1,
            -2.31,
            f32::MAX,
            -f32::MAX,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NAN,
        ];
        let (mut memory, jit, start) = machine(&code);
        let mut overflows = 0;
        for pick in 0..values.len().pow(3) {
            let of = |index: usize| values[index % values.len()];
            let lanes = |lanes: [f32; 4]| {
                let mut bytes = [0; 16];
                for (to, lane) in bytes.chunks_exact_mut(4).zip(lanes) {
                    to.copy_from_slice(&lane.to_bits().to_be_bytes());
                }
                bytes
            };
            let (x, y, z) = (of(pick), of(pick / 9), of(pick / 81));
            let mut cpu = start.clone();
            cpu.state.vr[2] = lanes([x, y, z, y]);
            cpu.state.vr[3] = lanes([x, 1.0, y, z]);
            let mut reference = cpu.clone();
            jit.execute(&mut cpu, &mut memory, 100, 0);
            while reference.step(&mut memory).is_ok() {}
            for register in [1, 4] {
                let value = |cpu: &PpcInterpreter| {
                    f32::from_bits(u32::from_be_bytes(
                        cpu.state.vr[register][..4].try_into().unwrap(),
                    ))
                };
                let (found, expected) = (value(&cpu), value(&reference));
                assert!(
                    found.to_bits() == expected.to_bits() || found.is_nan() && expected.is_nan(),
                    "{x} {y} {z}: {found} {expected}"
                );
                let inputs = [x, y, z];
                overflows +=
                    usize::from(found.is_nan() && inputs.iter().all(|input| input.is_finite()));
            }
        }
        assert_eq!(jit.interpreted.1.load(Ordering::Relaxed), 0);
        assert!(overflows > 100, "{overflows}");
    }

    #[test]
    fn a_spent_budget_stops_an_endless_loop() {
        let (mut memory, jit, mut cpu) = machine(&[0x3863_0001, 0x4BFF_FFFC]);
        let (done, error) = jit.execute(&mut cpu, &mut memory, 1000, 0);
        assert!(error.is_none());
        assert_eq!(done, 1000);
        assert_eq!(cpu.state.gpr[3], 500);
        assert_eq!(cpu.state.pc, CODE);
    }

    #[test]
    fn rewritten_code_is_compiled_again() {
        // li r3,1; sc
        let (mut memory, jit, mut cpu) = machine(&[0x3860_0001, 0x4400_0002]);
        jit.execute(&mut cpu, &mut memory, 10, 0);
        assert_eq!(cpu.state.gpr[3], 1);
        memory
            .write_u32_be(GuestAddress(CODE), 0x3860_0002)
            .unwrap();
        cpu.state.pc = CODE;
        jit.execute(&mut cpu, &mut memory, 10, 0);
        assert_eq!(cpu.state.gpr[3], 2);
    }

    #[test]
    fn an_unmapped_access_is_reported_at_its_instruction() {
        // nop; lwz r3,0(r4)
        let (mut memory, jit, mut cpu) = machine(&[0x6000_0000, 0x8064_0000]);
        cpu.state.gpr[4] = 0x7000_0000;
        let (done, error) = jit.execute(&mut cpu, &mut memory, 10, 0);
        assert_eq!(done, 1);
        assert!(error.is_some());
        assert_eq!(cpu.state.pc, CODE + 4);
    }
}
