//! Modules a title loads from its own files while it runs (`XexLoadImage`), and what it asks
//! about them. Follows Canary's `UserModule` and `XexModule::GetProcAddress`.

use super::*;
use crate::loader::load_xex2_image_with_keys;

const DLL_PROCESS_ATTACH: u64 = 1;

pub(super) struct UserModule {
    path: String,
    /// Address of its loader entry, which is what titles know it by.
    handle: u32,
    by_ordinal: FastMap<u16, u32>,
    by_name: HashMap<String, u32>,
    resources: Vec<crate::loader::XexResource>,
}

impl UserModule {
    pub(super) fn procedure(&self, symbol: &KernelImportSymbol) -> Option<u32> {
        match symbol {
            KernelImportSymbol::Ordinal(ordinal) => self.by_ordinal.get(ordinal).copied(),
            KernelImportSymbol::Name(name) => self.by_name.get(name).copied(),
        }
    }

    pub(super) fn resource(&self, name: &str) -> Option<crate::loader::XexResource> {
        self.resources.iter().find(|r| r.is_named(name)).copied()
    }
}

/// An entry point to call before the loading thread gets its answer.
struct Start {
    entry: u32,
    handle: u32,
}

#[derive(Default)]
pub(super) struct UserModules {
    /// Keys the images may be encrypted with.
    keys: Vec<[u8; 16]>,
    modules: Vec<UserModule>,
    starts: FastMap<ThreadId, Start>,
}

impl UserModules {
    pub(super) fn by_handle(&self, handle: u32) -> Option<&UserModule> {
        self.modules.iter().find(|module| module.handle == handle)
    }

    /// The handle of the module of that file name, with or without its folder.
    pub(super) fn handle_of(&self, name: &str) -> Option<u32> {
        let wanted = full_path(name);
        let same = |module: &&UserModule| {
            module.path == wanted || (!name.contains('\\') && file_name(&module.path) == name)
        };
        self.modules.iter().find(same).map(|module| module.handle)
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// Names without a folder are looked for beside the title.
fn full_path(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    if name.contains('\\') {
        name
    } else {
        format!("game:\\{name}")
    }
}

fn exports(image: &XexLoadedImage) -> (FastMap<u16, u32>, HashMap<String, u32>) {
    let base = image.layout.load_base;
    let bytes = |at: usize, length: usize| image.image.get(at..at.checked_add(length)?);
    let big = |at: usize| Some(u32::from_be_bytes(bytes(at, 4)?.try_into().ok()?));
    // The PE structures inside an image keep the byte order of the PC.
    let little = |at: usize| Some(u32::from_le_bytes(bytes(at, 4)?.try_into().ok()?));
    let mut by_ordinal = FastMap::default();
    let mut by_name = HashMap::new();
    let table = image.security.export_table;
    if let Some(table) = table.checked_sub(base).filter(|_| table != 0) {
        let table = table as usize;
        let mut read = || {
            let (high, count, first) = (big(table + 0x20)?, big(table + 0x24)?, big(table + 0x28)?);
            for index in 0..count.min(0x1_0000) {
                let offset = big(table + 0x2C + index as usize * 4)?;
                let address = offset.wrapping_add(high << 16);
                by_ordinal.insert(first.wrapping_add(index) as u16, address);
            }
            Some(())
        };
        read();
    }
    if let Some(directory) = image.exports_by_name {
        let directory = directory as usize;
        let mut read = || {
            let (functions, names) = (little(directory + 0x14)?, little(directory + 0x18)?);
            let table = |field: usize| Some(directory + little(directory + field)? as usize);
            let (addresses, name_table, ordinals) = (table(0x1C)?, table(0x20)?, table(0x24)?);
            let address = |index: usize| Some(base.wrapping_add(little(addresses + index * 4)?));
            if by_ordinal.is_empty() {
                for index in 0..functions.min(0x1_0000) {
                    by_ordinal.insert(index as u16, address(index as usize)?);
                }
            }
            for index in 0..names.min(0x1_0000) as usize {
                let start = directory + little(name_table + index * 4)? as usize;
                let text = image.image.get(start..)?;
                let length = text.iter().take(256).position(|byte| *byte == 0)?;
                let ordinal = bytes(ordinals + index * 2, 2)?;
                let ordinal = u16::from_le_bytes(ordinal.try_into().ok()?);
                let name = String::from_utf8_lossy(&text[..length]).into_owned();
                by_name.insert(name, address(usize::from(ordinal))?);
            }
            Some(())
        };
        read();
    }
    (by_ordinal, by_name)
}

impl KernelRuntime {
    /// The keys for the modules a title loads itself.
    pub fn set_module_keys(&self, keys: &[[u8; 16]]) {
        let mut modules = self.user_modules.lock().expect("user modules poisoned");
        modules.keys = keys.to_vec();
    }

    /// What `XexLoadImage` does for a file of the title: maps the image, connects its imports and
    /// has the calling thread run its entry point. Returns the module's handle.
    pub(super) fn user_module_loader(
        &self,
    ) -> impl Fn(KernelCallContext, &str) -> Result<u32, NtStatus> + Send + Sync + use<> {
        let user_modules = Arc::clone(&self.user_modules);
        let (processes, registry) = (self.processes.clone(), self.modules.clone());
        let (vfs, thunks) = (self.vfs.clone(), self.dynamic_thunks.clone());
        move |context, name| {
            // Held all along: two threads that load the same module get one.
            let mut known = user_modules.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            if let Some(handle) = known.handle_of(name) {
                return Ok(handle);
            }
            let path = full_path(name);
            let file = vfs.snapshot_file(&path).ok_or(STATUS_NO_SUCH_FILE_ERROR)?;
            let refuse = |error: &dyn fmt::Display| {
                eprintln!("kernel: cannot load the module {path}: {error}");
                STATUS_NO_SUCH_FILE_ERROR
            };
            let image =
                load_xex2_image_with_keys(&file, &known.keys).map_err(|error| refuse(&error))?;
            // Prepared apart: other threads run in the title's memory meanwhile.
            let mut staged = GuestAddressSpace::new();
            let imports = image
                .map_and_resolve_into(&mut staged, &registry)
                .map_err(|error| refuse(&error))?;
            let base = image.layout.load_base;
            processes
                .with_address_space_mut(context.process_id, |space| {
                    let mut placed = Vec::new();
                    for region in staged.regions() {
                        let result =
                            staged
                                .read_bytes(region.base, region.size)
                                .and_then(|bytes| {
                                    let (at, size) = (region.base, region.size);
                                    space.map_initialized(at, size, region.permissions, bytes)
                                });
                        if let Err(error) = result {
                            for at in placed {
                                let _ = space.unmap(at);
                            }
                            return Err(error);
                        }
                        placed.push(region.base);
                    }
                    Ok(())
                })
                .map_err(kernel_error_status)?
                .map_err(|error| refuse(&error))?;
            let mut table = thunks.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            for import in imports
                .iter()
                .filter(|import| import.variable_address.is_none())
            {
                table.by_pc.insert(
                    import.record_address,
                    (
                        import.library_name.clone(),
                        import.ordinal,
                        import.syscall_id,
                        import.implemented,
                    ),
                );
            }
            drop(table);
            let entry = image.layout.entry_point;
            let block = processes
                .allocate_shared_kernel_memory(0x68, 16, MemoryPermissions::READ_WRITE)
                .map_err(kernel_error_status)?;
            let mut bytes = [0_u8; 0x68];
            // The image base at +0x18 stays 0: the title's own lookup must ask the kernel.
            for (offset, value) in [
                (0x1C, base),
                (0x20, image.image.len() as u32),
                (0x38, image.image.len() as u32),
                (0x3C, entry),
                (0x40, 1 << 16),
            ] {
                bytes[offset..offset + 4].copy_from_slice(&u32::to_be_bytes(value));
            }
            processes
                .write_shared_kernel_bytes(block, &bytes)
                .map_err(kernel_error_status)?;
            let (by_ordinal, by_name) = exports(&image);
            eprintln!(
                "kernel: loaded {path} at {base:#010x}: {} exports, {} imports",
                by_ordinal.len().max(by_name.len()),
                imports.len()
            );
            known.modules.push(UserModule {
                path,
                handle: block.0,
                by_ordinal,
                by_name,
                resources: image.resources,
            });
            if entry != 0 {
                let handle = block.0;
                known
                    .starts
                    .insert(context.thread_id, Start { entry, handle });
            }
            Ok(block.0)
        }
    }

    /// After a system call, with the context at the instruction behind it: if the call loaded a
    /// module, the thread runs the module's entry point first.
    pub(super) fn start_loaded_module(&self, context: &mut PpcState, thread_id: ThreadId) {
        let start = self
            .user_modules
            .lock()
            .expect("user modules poisoned")
            .starts
            .remove(&thread_id);
        let Some(Start { entry, handle }) = start else {
            return;
        };
        let frame = GuestCallbackFrame {
            return_address: APC_RETURN_TRAMPOLINE,
            saved_context: context.clone(),
            previous_irql: self.current_irql(thread_id),
            kind: GuestCallbackKind::Restore,
        };
        self.callback_frames
            .lock()
            .expect("guest callback frame table poisoned")
            .entry(thread_id)
            .or_default()
            .push(frame);
        context.pc = entry;
        context.lr = u64::from(APC_RETURN_TRAMPOLINE);
        context.gpr[1] = context.gpr[1].wrapping_sub(0x100);
        context.gpr[3..6].copy_from_slice(&[u64::from(handle), DLL_PROCESS_ATTACH, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_without_a_folder_is_beside_the_title() {
        assert_eq!(full_path("Some.XEX"), "game:\\some.xex");
        assert_eq!(full_path("D:\\media\\Some.xex"), "d:\\media\\some.xex");
        assert_eq!(file_name("game:\\media\\some.xex"), "some.xex");
    }
}
