//! Flat host backing for one 32-bit guest address space.
//!
//! The whole 4 GiB guest range is one sparse host mapping, so a guest address turns into a host
//! pointer with a single addition. A byte per 4 KiB page says which direct accesses are allowed;
//! a page without the needed bit (unmapped, partial, protected, MMIO) sends the access to the
//! checked path in [`crate::address_space`]. This module holds the crate's memory `unsafe`.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

pub const PAGE_SIZE: u32 = 0x1000;
pub const PAGE_READ: u8 = 1;
pub const PAGE_WRITE: u8 = 2;
pub const PAGE_EXECUTE: u8 = 4;
/// The page holds guest code that has been recompiled: a write to it must invalidate that code.
/// The highest bit, next to `PAGE_LOOSE_WRITE`: one signed comparison tells whether recompiled code
/// may write.
pub const PAGE_COMPILED: u8 = 128;
/// Some mapped region of the page is readable/writable and none forbids it. Unlike `PAGE_READ`
/// and `PAGE_WRITE` this holds for pages a region covers only partly; recompiled code uses it,
/// like the console, whose protection is per page.
pub const PAGE_LOOSE_READ: u8 = 16;
pub const PAGE_LOOSE_WRITE: u8 = 64;

const SPACE: usize = 1 << 32;
/// Room after the last guest byte, so an access that starts in bounds never leaves the mapping.
const GUARD: usize = 0x1_0000;
const PAGES: usize = SPACE / PAGE_SIZE as usize;

struct Mapping {
    base: NonNull<u8>,
    size: usize,
    file: File,
}

// SAFETY: the mapping is plain shared memory; who may access it when is decided by the owners.
unsafe impl Send for Mapping {}
unsafe impl Sync for Mapping {}

impl Mapping {
    fn new(name: &std::ffi::CStr, size: usize, guard: usize) -> io::Result<Self> {
        // SAFETY: plain libc calls; every result is checked before use.
        unsafe {
            let fd = libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let file = File::from_raw_fd(fd);
            file.set_len((size + guard) as u64)?;
            let base = libc::mmap(
                std::ptr::null_mut(),
                size + guard,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_NORESERVE,
                fd,
                0,
            );
            if base == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                base: NonNull::new(base.cast()).expect("mmap returned a non-null address"),
                size: size + guard,
                file,
            })
        }
    }

    /// Replaces `[offset, offset + length)` of this mapping with a range of `other`.
    fn mirror(&self, offset: usize, other: &Self, source: usize, length: usize) -> io::Result<()> {
        assert!(offset + length <= self.size && source + length <= other.size);
        // SAFETY: the target range lies inside this mapping, which this object owns.
        let result = unsafe {
            libc::mmap(
                self.base.as_ptr().add(offset).cast(),
                length,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED | libc::MAP_FIXED | libc::MAP_NORESERVE,
                other.file.as_raw_fd(),
                source as libc::off_t,
            )
        };
        if result == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: base/size are the mapping created in `new`.
        unsafe { libc::munmap(self.base.as_ptr().cast(), self.size) };
    }
}

/// The backing store of one guest address space.
pub struct GuestArena {
    memory: Mapping,
    pages: Mapping,
    /// A write hit a page that holds recompiled code since the last [`Self::take_code_dirty`].
    code_dirty: AtomicBool,
}

impl std::fmt::Debug for GuestArena {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GuestArena")
    }
}

impl GuestArena {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            memory: Mapping::new(c"xenia-guest", SPACE, GUARD)?,
            pages: Mapping::new(c"xenia-pages", PAGES, 0)?,
            code_dirty: AtomicBool::new(false),
        })
    }

    /// Makes a 16 MiB aligned range show the memory and page flags of another arena.
    pub fn mirror_from(&self, other: &Self, base: u32, length: usize) -> io::Result<()> {
        self.show(base, other, base, length)
    }

    /// Makes a range of this arena a second view of another one: same bytes, same page flags.
    pub fn alias(&self, view: u32, target: u32, length: usize) -> io::Result<()> {
        self.show(view, self, target, length)
    }

    fn show(&self, view: u32, other: &Self, target: u32, length: usize) -> io::Result<()> {
        assert!((view | target) & 0xFF_FFFF == 0 && length & 0xFF_FFFF == 0);
        let page = |address: u32| (address / PAGE_SIZE) as usize;
        self.memory
            .mirror(view as usize, &other.memory, target as usize, length)?;
        self.pages.mirror(
            page(view),
            &other.pages,
            page(target),
            length / PAGE_SIZE as usize,
        )
    }

    fn page(&self, index: usize) -> &AtomicU8 {
        assert!(index < PAGES);
        // SAFETY: in bounds of the page table, which lives as long as self.
        unsafe { AtomicU8::from_ptr(self.pages.base.as_ptr().add(index)) }
    }

    pub fn set_page_flags(&self, first: usize, last_exclusive: usize, flags: u8) {
        for index in first..last_exclusive {
            self.page(index).store(flags, Ordering::Release);
        }
    }

    pub fn page_flags(&self, address: u32) -> u8 {
        self.page((address / PAGE_SIZE) as usize)
            .load(Ordering::Acquire)
    }

    pub fn mark_compiled(&self, address: u32) {
        self.page((address / PAGE_SIZE) as usize)
            .fetch_or(PAGE_COMPILED, Ordering::AcqRel);
    }

    pub fn code_dirty(&self) -> bool {
        self.code_dirty.load(Ordering::Relaxed)
    }

    pub fn take_code_dirty(&self) -> bool {
        self.code_dirty.load(Ordering::Relaxed) && self.code_dirty.swap(false, Ordering::AcqRel)
    }

    /// Forgets every compiled mark (after the recompiler dropped all its code).
    pub fn clear_compiled(&self) {
        for index in 0..PAGES {
            let page = self.page(index);
            if page.load(Ordering::Relaxed) & PAGE_COMPILED != 0 {
                page.fetch_and(!PAGE_COMPILED, Ordering::AcqRel);
            }
        }
    }

    fn check(address: u32, length: usize) {
        assert!(
            address as usize + length <= SPACE,
            "guest range out of bounds"
        );
    }

    /// The bytes of a guest range. The caller has established that the range is mapped, and owns
    /// the address space (shared borrow) while the slice lives.
    pub(crate) fn slice(&self, address: u32, length: usize) -> &[u8] {
        Self::check(address, length);
        // SAFETY: in bounds; writers need the owner's exclusive borrow or its lock.
        unsafe {
            std::slice::from_raw_parts(self.memory.base.as_ptr().add(address as usize), length)
        }
    }

    /// Copies into a guest range, noting writes to recompiled code.
    pub(crate) fn write(&self, address: u32, data: &[u8]) {
        Self::check(address, data.len());
        if data.is_empty() {
            return;
        }
        let first = (address / PAGE_SIZE) as usize;
        let last = ((address as usize) + data.len() - 1) / PAGE_SIZE as usize;
        if (first..=last).any(|page| self.page(page).load(Ordering::Relaxed) & PAGE_COMPILED != 0) {
            self.code_dirty.store(true, Ordering::Release);
        }
        // SAFETY: in bounds; the source is a distinct Rust slice.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                self.memory.base.as_ptr().add(address as usize),
                data.len(),
            );
        }
    }

    /// Zeroes a range, giving whole pages back to the host.
    pub(crate) fn clear(&self, address: u32, length: usize) {
        Self::check(address, length);
        let start = address as usize;
        let end = start + length;
        let page = PAGE_SIZE as usize;
        let inner_start = start.next_multiple_of(page).min(end);
        let inner_end = (end / page * page).max(inner_start);
        let base = self.memory.base.as_ptr();
        // SAFETY: every range lies inside [start, end), which is in bounds.
        unsafe {
            std::ptr::write_bytes(base.add(start), 0, inner_start - start);
            std::ptr::write_bytes(base.add(inner_end), 0, end - inner_end);
            if inner_end > inner_start
                && libc::madvise(
                    base.add(inner_start).cast(),
                    inner_end - inner_start,
                    libc::MADV_REMOVE,
                ) != 0
            {
                std::ptr::write_bytes(base.add(inner_start), 0, inner_end - inner_start);
            }
        }
    }

    pub fn memory_base(&self) -> *mut u8 {
        self.memory.base.as_ptr()
    }

    pub fn page_table(&self) -> *const u8 {
        self.pages.base.as_ptr()
    }
}

/// Unlocked access to the plain-memory pages of one address space, for the guest CPU.
#[derive(Clone, Debug)]
pub struct FlatMemory {
    arena: Arc<GuestArena>,
}

impl FlatMemory {
    pub fn new(arena: Arc<GuestArena>) -> Self {
        Self { arena }
    }

    pub fn arena(&self) -> &Arc<GuestArena> {
        &self.arena
    }

    #[inline(always)]
    fn allowed(&self, address: u32, length: usize, required: u8, forbidden: u8) -> bool {
        let Some(last) = address.checked_add(length as u32 - 1) else {
            return false;
        };
        let pages = self.arena.pages.base.as_ptr();
        // SAFETY: a page index of a u32 address is below PAGES.
        let flags = |address: u32| unsafe {
            AtomicU8::from_ptr(pages.add((address / PAGE_SIZE) as usize)).load(Ordering::Relaxed)
        };
        let mask = required | forbidden;
        flags(address) & mask == required && flags(last) & mask == required
    }

    /// Reads up to 4096 bytes if both ends lie in pages that allow direct reads.
    #[inline(always)]
    pub fn read<const N: usize>(&self, address: u32) -> Option<[u8; N]> {
        // SAFETY: the pages are mapped; guest races read torn data at worst, as on hardware.
        self.allowed(address, N, PAGE_READ, 0).then(|| unsafe {
            self.arena
                .memory
                .base
                .as_ptr()
                .add(address as usize)
                .cast::<[u8; N]>()
                .read_unaligned()
        })
    }

    /// Copies out as many bytes as lie in readable pages from `address` on; returns the count.
    pub fn copy_out(&self, address: u32, out: &mut [u8]) -> usize {
        let mut done = 0;
        while done < out.len() {
            let Some(at) = u32::try_from(done)
                .ok()
                .and_then(|done| address.checked_add(done))
            else {
                break;
            };
            if self.arena.page_flags(at) & PAGE_LOOSE_READ == 0 {
                break;
            }
            let length = ((PAGE_SIZE - at % PAGE_SIZE) as usize).min(out.len() - done);
            // SAFETY: the page is mapped and `length` stays inside it; `out` is host memory.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.arena.memory.base.as_ptr().add(at as usize),
                    out[done..].as_mut_ptr(),
                    length,
                );
            }
            done += length;
        }
        done
    }

    /// Appends the guest words from an aligned `address` on, in host order, as far as they lie in
    /// readable pages; returns how many.
    pub fn copy_words(&self, address: u32, count: usize, out: &mut Vec<u32>) -> usize {
        debug_assert!(address & 3 == 0, "misaligned guest words");
        out.reserve(count);
        let mut done = 0;
        while done < count {
            let Some(at) = u32::try_from(done * 4)
                .ok()
                .and_then(|done| address.checked_add(done))
            else {
                break;
            };
            if self.arena.page_flags(at) & PAGE_LOOSE_READ == 0 {
                break;
            }
            let length = ((PAGE_SIZE - at % PAGE_SIZE) as usize / 4).min(count - done);
            // SAFETY: the page is mapped and the words stay inside it; guest races read torn data
            // at worst.
            let start = unsafe { self.arena.memory.base.as_ptr().add(at as usize) }.cast::<u32>();
            out.extend((0..length).map(|index| {
                // SAFETY: as above.
                u32::from_be(unsafe { start.add(index).read_unaligned() })
            }));
            done += length;
        }
        done
    }

    /// Has the processor fetch these bytes, for a reader who comes to them soon. Reading many
    /// places far from each other takes a fraction of the time if all are asked for first.
    pub fn prefetch(&self, address: u32, length: u32) {
        #[cfg(target_arch = "x86_64")]
        for line in 0..(address % 64 + length).div_ceil(64) {
            use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
            let at = (address & !63).wrapping_add(line * 64) as usize;
            // SAFETY: an address inside the arena's mapping; a prefetch never faults.
            unsafe { _mm_prefetch::<_MM_HINT_T0>(self.arena.memory.base.as_ptr().add(at).cast()) };
        }
        #[cfg(not(target_arch = "x86_64"))]
        let _ = (address, length);
    }

    /// Hash of the `length` bytes from `address` on, or of as many as [`Self::copy_out`] would copy.
    pub fn content_hash(&self, address: u32, length: u32) -> u64 {
        let end = u64::from(address) + u64::from(length);
        let mut at = u64::from(address);
        while at < end
            && u32::try_from(at).is_ok_and(|at| self.arena.page_flags(at) & PAGE_LOOSE_READ != 0)
        {
            at = (at / u64::from(PAGE_SIZE) + 1) * u64::from(PAGE_SIZE);
        }
        let length = at.min(end) - u64::from(address);
        // What lies further on the processor foresees by itself.
        self.prefetch(address, length.min(1024) as u32);
        // SAFETY: an address inside the arena's mapping.
        let start = unsafe { self.arena.memory.base.as_ptr().add(address as usize) };
        crate::fast_hash::content_hash_with(
            length as usize,
            // SAFETY: inside `length`, whose pages are mapped; guest races read torn data at worst.
            |at| u64::from_le(unsafe { start.add(at).cast::<u64>().read_unaligned() }),
            // SAFETY: as above.
            |at| unsafe { start.add(at).read() },
        )
    }

    /// Whether an aligned word lies in memory that may be written.
    pub fn word_writable(&self, address: u32) -> bool {
        address & 3 == 0 && self.arena.page_flags(address) & PAGE_LOOSE_WRITE != 0
    }

    /// Stores an aligned guest word for guest threads running meanwhile: whoever sees it also
    /// sees everything written before it. The caller has checked [`Self::word_writable`].
    pub fn publish_word(&self, address: u32, word: u32) {
        assert!(address & 3 == 0, "misaligned guest word");
        if self.arena.page_flags(address) & PAGE_COMPILED != 0 {
            self.arena.code_dirty.store(true, Ordering::Release);
        }
        // SAFETY: aligned, and every u32 address lies inside the arena's mapping.
        unsafe {
            std::sync::atomic::AtomicU32::from_ptr(
                self.arena.memory.base.as_ptr().add(address as usize).cast(),
            )
        }
        .store(word.to_be(), Ordering::Release);
    }

    #[inline(always)]
    pub fn write<const N: usize>(&self, address: u32, data: [u8; N]) -> bool {
        let allowed = self.allowed(address, N, PAGE_WRITE, PAGE_COMPILED);
        if allowed {
            // SAFETY: as in `read`; the pages are writable and hold no recompiled code.
            unsafe {
                self.arena
                    .memory
                    .base
                    .as_ptr()
                    .add(address as usize)
                    .cast::<[u8; N]>()
                    .write_unaligned(data);
            }
        }
        allowed
    }

    /// [`Self::read`] by the rules of recompiled code: pages that regions cover only partly count
    /// too. The kernel's own structures (KPCR, KTHREAD) share such pages.
    pub fn read_loose<const N: usize>(&self, address: u32) -> Option<[u8; N]> {
        // SAFETY: as in `read`.
        self.allowed(address, N, PAGE_LOOSE_READ, 0)
            .then(|| unsafe {
                self.arena
                    .memory
                    .base
                    .as_ptr()
                    .add(address as usize)
                    .cast::<[u8; N]>()
                    .read_unaligned()
            })
    }

    /// [`Self::write`] by the rules of recompiled code.
    pub fn write_loose<const N: usize>(&self, address: u32, data: [u8; N]) -> bool {
        let allowed = self.allowed(address, N, PAGE_LOOSE_WRITE, PAGE_COMPILED);
        if allowed {
            // SAFETY: as in `write`.
            unsafe {
                self.arena
                    .memory
                    .base
                    .as_ptr()
                    .add(address as usize)
                    .cast::<[u8; N]>()
                    .write_unaligned(data);
            }
        }
        allowed
    }

    /// Replaces the aligned big-endian word of 4 or 8 bytes at `address` by `new` if it still
    /// holds `expected`. `None` where there is no ordinary memory. By the rules of recompiled code,
    /// whose own exchanges it must exclude; on a page with such code it notes the write.
    pub fn compare_exchange(
        &self,
        address: u32,
        width: usize,
        expected: u64,
        new: u64,
    ) -> Option<bool> {
        use std::sync::atomic::{AtomicU32, AtomicU64};
        assert!(address as usize % width == 0, "misaligned guest word");
        if !self.allowed(address, width, PAGE_LOOSE_READ | PAGE_LOOSE_WRITE, 0) {
            return None;
        }
        if self.arena.page_flags(address) & PAGE_COMPILED != 0 {
            self.arena.code_dirty.store(true, Ordering::Release);
        }
        // SAFETY: aligned, inside the arena's mapping, and the page is readable and writable.
        unsafe {
            let word = self.arena.memory.base.as_ptr().add(address as usize);
            Some(match width {
                4 => AtomicU32::from_ptr(word.cast())
                    .compare_exchange(
                        (expected as u32).to_be(),
                        (new as u32).to_be(),
                        Ordering::SeqCst,
                        Ordering::SeqCst,
                    )
                    .is_ok(),
                8 => AtomicU64::from_ptr(word.cast())
                    .compare_exchange(
                        expected.to_be(),
                        new.to_be(),
                        Ordering::SeqCst,
                        Ordering::SeqCst,
                    )
                    .is_ok(),
                _ => return None,
            })
        }
    }

    #[inline(always)]
    pub fn fetch(&self, address: u32) -> Option<u32> {
        if address & 3 != 0 || !self.allowed(address, 4, PAGE_EXECUTE, 0) {
            return None;
        }
        // SAFETY: as in `read`.
        Some(u32::from_be(unsafe {
            self.arena
                .memory
                .base
                .as_ptr()
                .add(address as usize)
                .cast::<u32>()
                .read_unaligned()
        }))
    }
}

/// The committed bytes of one region, inside the arena of its address space.
#[derive(Debug)]
pub(crate) struct Backing {
    arena: Arc<GuestArena>,
    base: u32,
    size: usize,
}

impl Backing {
    /// Zero-filled backing for a new region.
    pub(crate) fn zeroed(arena: &Arc<GuestArena>, base: u32, size: usize) -> Self {
        arena.clear(base, size);
        Self::existing(arena, base, size)
    }

    /// Backing that keeps the bytes already in the arena.
    pub(crate) fn existing(arena: &Arc<GuestArena>, base: u32, size: usize) -> Self {
        Self {
            arena: Arc::clone(arena),
            base,
            size,
        }
    }

    fn contains(&self, address: u32, length: usize) -> bool {
        let start = u64::from(address);
        start >= u64::from(self.base)
            && start + length as u64 <= u64::from(self.base) + self.size as u64
    }

    pub(crate) fn read(&self, address: u32, length: usize) -> Option<&[u8]> {
        self.contains(address, length)
            .then(|| self.arena.slice(address, length))
    }

    pub(crate) fn write(&mut self, address: u32, data: &[u8]) -> Option<()> {
        self.contains(address, data.len())
            .then(|| self.arena.write(address, data))
    }
}
