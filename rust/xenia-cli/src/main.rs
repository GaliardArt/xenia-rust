mod content_store;
mod freeze;
mod host_input;
mod message_box;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::env;
use std::error::Error;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use xenia_core::{
    GuestAddress, GuestProcessState, GuestThreadState, KernelExportKind, KernelImportSymbol,
    KernelRuntime, ParallelCpus, PpcInterpreter, STATUS_NOT_SUPPORTED, Turn,
    XEX_HEADER_ENTRY_POINT, decode_pm4_packets, load_xex2_image, load_xex2_image_with_keys,
    parse_xbox_pe32, parse_xex2_header, parse_xex2_security_info,
};

/// `$XDG_CACHE_HOME`, or its default in the home directory.
fn cache_directory() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
}

fn ash_api_major(version: u32) -> u32 {
    version >> 22
}

fn ash_api_minor(version: u32) -> u32 {
    (version >> 12) & 0x3FF
}

fn ash_api_patch(version: u32) -> u32 {
    version & 0xFFF
}

/// This shape check is independent of backend availability. It does not
/// certify shader translation, RT residency, coverage or Vulkan readback.
fn guest_triangle_shape_gate(draw: &xenia_core::GpuDrawCommand) -> &'static str {
    if draw.primitive_type != 4 {
        "unsupported-primitive"
    } else if draw.index_count != 3 {
        "unsupported-index-count"
    } else {
        "shape-eligible-only"
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("xenia-rust: {error}");
        std::process::exit(2);
    }
}

/// Retail XEX keys the user keeps outside the repository: one 32-hex-digit key per line in
/// `$XENIA_KEYS` or `~/.config/xenia-rust/xex-keys.txt` (`#` starts a comment).
fn user_xex_keys() -> Vec<String> {
    let path = env::var_os("XENIA_KEYS")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .map(|home| std::path::PathBuf::from(home).join(".config/xenia-rust/xex-keys.txt"))
        });
    let Some(text) = path.and_then(|path| fs::read_to_string(path).ok()) else {
        return Vec::new();
    };
    text.lines()
        .map(|line| line.split('#').next().unwrap_or("").trim().to_owned())
        .filter(|line| line.len() == 32 && line.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .collect()
}

/// `xenia-rust run TITLE [options]` opens a title the way a user would: a XEX, or an STFS
/// package (XBLA / Games on Demand). It is `probe-title` with the settings a real run needs
/// (all six CPUs, Vulkan, display interrupts, no practical instruction limit) and the keys
/// from the user's key file; the options after the title are passed through.
fn launcher_arguments(arguments: Vec<String>) -> Vec<String> {
    if arguments.first().map(String::as_str) != Some("run") {
        return arguments;
    }
    let mut out = vec!["probe-title".to_owned()];
    out.extend(arguments.into_iter().skip(1).take(1));
    out.extend(
        [
            "--diagnostic-all-cpus",
            "--diagnostic-gpu-vulkan",
            "--diagnostic-gpu-present",
            "--diagnostic-display-interrupts",
            "--lenient-edram",
            "--lenient-exports",
            "--virtual-gamepad",
            "--jit",
            "--renderer",
            "--audio",
            "--profile",
            "Player",
        ]
        .map(str::to_owned),
    );
    let extra: Vec<String> = env::args().skip(3).collect();
    if !extra.iter().any(|a| a == "--diagnostic-instruction-limit") {
        out.push("--diagnostic-instruction-limit".to_owned());
        // No limit: the JIT runs more than a billion instructions per second.
        out.push((usize::MAX >> 1).to_string());
    }
    if !extra.iter().any(|a| a == "--content-dir")
        && let Some(directory) = default_content_directory()
    {
        out.push("--content-dir".to_owned());
        out.push(directory);
    }
    for key in user_xex_keys() {
        out.push("--xex-key".to_owned());
        out.push(key);
    }
    out.extend(extra);
    out
}

/// Where `run` keeps saved games: `$XDG_DATA_HOME/xenia-rust/content`.
fn default_content_directory() -> Option<String> {
    let data = env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".local/share")))?;
    let directory = data.join("xenia-rust/content");
    std::fs::create_dir_all(&directory).ok()?;
    directory.into_os_string().into_string().ok()
}

/// Separates a disc image from a package on it in the path of a title.
const INSIDE_DISC: &str = "::";

/// `disc.iso::content\\...` as the disc image and the package on it that is the title.
fn split_title_path(path: &str) -> (&str, Option<&str>) {
    match path.rsplit_once(INSIDE_DISC) {
        Some((disc, package)) if !std::path::Path::new(path).exists() => (disc, Some(package)),
        _ => (path, None),
    }
}

/// Starts this program again, with the same options, for a package on the disc at `disc`.
fn start_title_on_disc(disc: &str, package: &str) -> io::Error {
    use std::os::unix::process::CommandExt;
    let program = match env::current_exe() {
        Ok(program) => program,
        Err(error) => return error,
    };
    let mut arguments: Vec<String> = env::args().skip(1).collect();
    arguments[1] = format!("{disc}{INSIDE_DISC}{package}");
    std::process::Command::new(program).args(arguments).exec()
}

fn run() -> Result<(), Box<dyn Error>> {
    let mut args = launcher_arguments(env::args().skip(1).collect()).into_iter();
    match args.next().as_deref() {
        Some("probe-vulkan") => {
            if args.next().is_some() {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "unexpected probe-vulkan arguments",
                )
                .into());
            }
            let backend = xenia_vulkan::VulkanBackend::new()?;
            let device = backend.device_info();
            println!("Vulkan device: {}", device.name);
            println!(
                "  API: {}.{}.{}",
                ash_api_major(device.api_version),
                ash_api_minor(device.api_version),
                ash_api_patch(device.api_version)
            );
            println!(
                "  Vendor: 0x{:04X}, Device: 0x{:04X}",
                device.vendor_id, device.device_id
            );
            println!("  Graphics queue family: {}", device.queue_family_index);
            println!("  Device initialized: {}", backend.is_device_initialized());
            println!(
                "  Guest rendering: NOT IMPLEMENTED (shader translator and rasterizer pending)"
            );
            Ok(())
        }
        #[cfg(target_os = "linux")]
        Some("probe-present") => {
            if args.next().is_some() {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "unexpected probe-present arguments",
                )
                .into());
            }
            let presenter = xenia_vulkan::present_xlib::XlibVulkanPresenterService::new(
                640,
                480,
                "Xenia Rust — Vulkan WSI diagnostic",
            )
            .map_err(io::Error::other)?;
            let width = 1280_u32;
            let height = 720_u32;
            let physical_base = 0x0010_0000;
            let pitch_pixels = width.div_ceil(32) * 32;
            let request = xenia_core::GpuSwapRequest {
                ring_physical_base: 0,
                read_index: 0,
                frontbuffer_physical_address: physical_base,
                width,
                height,
                texture_fetch: Some([
                    2 | ((pitch_pixels / 32) << 22),
                    physical_base | 6,
                    (width - 1) | ((height - 1) << 13),
                    0x0000_0d10,
                    0,
                    1 << 9,
                ]),
            };
            let mut read_guest = |address| {
                let offset = address - physical_base;
                let y = offset / (pitch_pixels * 4);
                let x = (offset % (pitch_pixels * 4)) / 4;
                let color = match (x < width / 2, y < height / 2) {
                    (true, true) => [255, 0, 0, 255],
                    (false, true) => [0, 255, 0, 255],
                    (true, false) => [0, 0, 255, 255],
                    (false, false) => [0, 0, 0, 255],
                };
                Some(u32::from_be_bytes(color))
            };
            let report = presenter
                .present_guest_swap_request(&request, &mut read_guest)
                .map_err(io::Error::other)?;
            println!(
                "HOST_WSI_PRESENT_ACCEPTED: device={:?} extent={}x{} suboptimal={} host_pattern=true guest_memory_fixture=true guest_extent={}x{} guest_frame=false",
                report.device_name, report.width, report.height, report.suboptimal, width, height
            );
            std::thread::sleep(Duration::from_secs(3));
            Ok(())
        }
        Some("inspect-xex") => {
            let path = args
                .next()
                .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "missing XEX file path"))?;
            if args.next().is_some() {
                return Err(
                    io::Error::new(ErrorKind::InvalidInput, "unexpected extra arguments").into(),
                );
            }

            let bytes = fs::read(&path)?;
            let header = parse_xex2_header(&bytes)?;
            println!("XEX2 header: {path}");
            println!("  module flags:        0x{:08X}", header.module_flags);
            println!("  header size:         0x{:08X}", header.header_size);
            println!("  reserved:            0x{:08X}", header.reserved);
            println!(
                "  security info offset: 0x{:08X}",
                header.security_info_offset
            );
            println!("  optional headers:    {}", header.optional_headers.len());
            match parse_xex2_security_info(&bytes, &header) {
                Ok(security) => {
                    println!("  image size:          0x{:08X}", security.image_size);
                    println!("  load address:        0x{:08X}", security.load_address);
                    println!("  image flags:         0x{:08X}", security.image_flags);
                    println!("  page descriptors:    {}", security.page_descriptors.len());
                }
                Err(error) => println!("  security info:       unavailable ({error})"),
            }
            match load_xex2_image(&bytes) {
                Ok(image) => {
                    println!("  load profile:        unencrypted, none/basic compression");
                    println!("  mapped base:         0x{:08X}", image.layout.load_base);
                    println!("  entry point:         0x{:08X}", image.layout.entry_point);
                    println!("  PE sections:         {}", image.layout.sections.len());
                }
                Err(error) => println!("  image load profile:  not available ({error})"),
            }
            if let Some(entry_point) = header.optional_header_value(XEX_HEADER_ENTRY_POINT) {
                println!("  entry point:         0x{entry_point:08X}");
            }
            for (index, optional) in header.optional_headers.iter().enumerate() {
                println!(
                    "    [{index:03}] key=0x{:08X} value=0x{:08X}",
                    optional.key, optional.value
                );
            }
            Ok(())
        }
        Some("inspect-pe") => {
            let path = args
                .next()
                .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "missing PE image path"))?;
            if args.next().is_some() {
                return Err(
                    io::Error::new(ErrorKind::InvalidInput, "unexpected extra arguments").into(),
                );
            }

            let bytes = fs::read(&path)?;
            let image = parse_xbox_pe32(&bytes)?;
            println!("Xbox 360 PE32 image: {path}");
            println!("  image base:          0x{:08X}", image.image_base);
            println!("  entry-point RVA:     0x{:08X}", image.entry_point_rva);
            println!("  subsystem:           {}", image.subsystem);
            println!("  sections:             {}", image.sections.len());
            for (index, section) in image.sections.iter().enumerate() {
                let name = String::from_utf8_lossy(&section.name);
                println!(
                    "    [{index:03}] {} RVA=0x{:08X} size=0x{:X} flags=0x{:08X}",
                    name.trim_end_matches(char::from(0)),
                    section.virtual_address,
                    section.virtual_size,
                    section.characteristics
                );
            }
            Ok(())
        }
        Some("probe-title") => {
            let path = args
                .next()
                .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "missing XEX file path"))?;
            let mut skip_xsdk_sbrk_log = false;
            let mut trace_xsdk_reentry = false;
            let mut trace_hot_loop = false;
            let mut diagnostic_gpu_vulkan = false;
            let mut diagnostic_gpu_present = false;
            let mut diagnostic_display_interrupts = false;
            let mut virtual_gamepad = false;
            let mut diagnostic_audio_callbacks = false;
            let mut audio = false;
            let mut diagnostic_deterministic = false;
            let mut diagnostic_all_cpus = false;
            let mut jit = false;
            let mut renderer = false;
            let mut press_back_at: Option<usize> = None;
            // Button mask injected at `press_back_at` (default XINPUT_GAMEPAD_BACK).
            let mut press_mask: u16 = 0x0020;
            // Instruction count at which the injected buttons are released again (optional).
            let mut release_at: Option<usize> = None;
            // When set, the injected buttons toggle pressed/released every N instructions
            // after the first press (to step through screens that need repeated presses).
            let mut pulse_every: Option<usize> = None;
            let mut poll_script: Option<xenia_core::input::PollScript> = None;
            let mut poll_clock = false;
            let mut pulse_next: Option<(usize, bool)> = None;
            let mut xex_keys: Vec<[u8; 16]> = Vec::new();
            let mut game_dir: Option<String> = None;
            let mut content_dir: Option<String> = None;
            let mut profile: Option<String> = None;
            let mut instruction_limit = 1_000_000_usize;
            let mut custom_instruction_limit = false;
            // `--diagnostic-stop-after-swap N` ends the run N instructions after the first
            // swap the command processor observed, so a bounded run lands after the frame
            // however fast the interpreter is (a fixed instruction count does not).
            let mut stop_after_swap: Option<usize> = None;
            let mut lenient_exports = false;
            while let Some(argument) = args.next() {
                match argument.as_str() {
                    "--diagnostic-skip-xsdk-sbrk-log" if !skip_xsdk_sbrk_log => {
                        skip_xsdk_sbrk_log = true;
                    }
                    "--diagnostic-trace-xsdk-reentry" if !trace_xsdk_reentry => {
                        trace_xsdk_reentry = true;
                    }
                    "--diagnostic-trace-hot-loop" if !trace_hot_loop => {
                        trace_hot_loop = true;
                    }
                    "--diagnostic-gpu-vulkan" if !diagnostic_gpu_vulkan => {
                        diagnostic_gpu_vulkan = true;
                    }
                    "--lenient-edram" => {
                        xenia_vulkan::gpu_draw_bridge::set_lenient_unwritten_edram_resolve(true);
                    }
                    "--lenient-exports" => {
                        lenient_exports = true;
                    }
                    "--virtual-gamepad" => {
                        virtual_gamepad = true;
                    }
                    "--diagnostic-gpu-present" if !diagnostic_gpu_present => {
                        diagnostic_gpu_present = true;
                    }
                    "--profile" if profile.is_none() => {
                        profile = Some(args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing --profile name")
                        })?);
                    }
                    "--content-dir" if content_dir.is_none() => {
                        content_dir = Some(args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing --content-dir value")
                        })?);
                    }
                    "--game-dir" if game_dir.is_none() => {
                        game_dir = Some(args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing --game-dir value")
                        })?);
                    }
                    "--xex-key" => {
                        let value = args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing --xex-key value")
                        })?;
                        let bad = || {
                            io::Error::new(ErrorKind::InvalidInput, "--xex-key needs 32 hex digits")
                        };
                        if value.len() != 32 || !value.is_ascii() {
                            return Err(bad().into());
                        }
                        let mut key = [0_u8; 16];
                        for (index, byte) in key.iter_mut().enumerate() {
                            *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)
                                .map_err(|_| bad())?;
                        }
                        xex_keys.push(key);
                    }
                    "--diagnostic-poll-clock" => {
                        poll_clock = true;
                    }
                    "--diagnostic-input-script" => {
                        let value = args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing START,ON,PERIOD,MASK")
                        })?;
                        let bad = || {
                            io::Error::new(
                                ErrorKind::InvalidInput,
                                "--diagnostic-input-script expects START,ON,PERIOD,HEXMASK",
                            )
                        };
                        let parts: Vec<&str> = value.split(',').collect();
                        let [start, on, period, mask] = parts[..] else {
                            return Err(bad().into());
                        };
                        poll_script = Some(xenia_core::input::PollScript {
                            start: start.parse().map_err(|_| bad())?,
                            on: on.parse().map_err(|_| bad())?,
                            period: period.parse().map_err(|_| bad())?,
                            mask: u16::from_str_radix(mask.trim_start_matches("0x"), 16)
                                .map_err(|_| bad())?,
                        });
                    }
                    "--diagnostic-pulse-every" => {
                        let value = args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing instruction count")
                        })?;
                        pulse_every =
                            Some(value.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(
                                || io::Error::new(ErrorKind::InvalidInput, "invalid pulse period"),
                            )?);
                    }
                    "--diagnostic-release-at" => {
                        let value = args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing instruction count")
                        })?;
                        release_at = Some(value.parse::<usize>().map_err(|_| {
                            io::Error::new(ErrorKind::InvalidInput, "invalid instruction count")
                        })?);
                    }
                    "--diagnostic-press-mask" => {
                        let value = args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing button mask")
                        })?;
                        press_mask = u16::from_str_radix(value.trim_start_matches("0x"), 16)
                            .map_err(|_| {
                                io::Error::new(
                                    ErrorKind::InvalidInput,
                                    "invalid hexadecimal button mask",
                                )
                            })?;
                    }
                    "--diagnostic-press-back-at" if press_back_at.is_none() => {
                        let value = args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing instruction count")
                        })?;
                        press_back_at = Some(value.parse::<usize>().map_err(|_| {
                            io::Error::new(ErrorKind::InvalidInput, "invalid instruction count")
                        })?);
                    }
                    "--jit" if !jit => jit = true,
                    "--renderer" if !renderer => renderer = true,
                    "--audio" if !audio => audio = true,
                    "--diagnostic-all-cpus" if !diagnostic_all_cpus => {
                        diagnostic_all_cpus = true;
                    }
                    "--diagnostic-stop-after-swap" if stop_after_swap.is_none() => {
                        let value = args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing stop-after-swap value")
                        })?;
                        stop_after_swap = Some(value.parse::<usize>().map_err(|_| {
                            io::Error::new(ErrorKind::InvalidInput, "invalid stop-after-swap value")
                        })?);
                    }
                    "--diagnostic-deterministic-interrupts" if !diagnostic_deterministic => {
                        diagnostic_deterministic = true;
                    }
                    "--diagnostic-audio-callbacks" if !diagnostic_audio_callbacks => {
                        diagnostic_audio_callbacks = true;
                    }
                    "--diagnostic-display-interrupts" if !diagnostic_display_interrupts => {
                        diagnostic_display_interrupts = true;
                    }
                    "--diagnostic-instruction-limit" if !custom_instruction_limit => {
                        let value = args.next().ok_or_else(|| {
                            io::Error::new(ErrorKind::InvalidInput, "missing instruction limit")
                        })?;
                        let limit = value.parse::<usize>().map_err(|_| {
                            io::Error::new(ErrorKind::InvalidInput, "invalid instruction limit")
                        })?;
                        if limit == 0 {
                            return Err(io::Error::new(
                                ErrorKind::InvalidInput,
                                "the instruction limit must be positive",
                            )
                            .into());
                        }
                        instruction_limit = limit;
                        custom_instruction_limit = true;
                    }
                    _ => {
                        return Err(io::Error::new(
                            ErrorKind::InvalidInput,
                            "unexpected or repeated probe-title argument",
                        )
                        .into());
                    }
                }
            }
            let mut stfs_files: Vec<(String, Vec<u8>)> = Vec::new();
            let mut disc: Option<(Arc<fs::File>, Vec<xenia_core::xiso::XisoEntry>)> = None;
            let mut raw = Vec::new();
            let (path, package_on_disc) = split_title_path(&path);
            if let Some(package) = package_on_disc {
                let error = |error| {
                    let text = format!("{package} of the disc image: {error:?}");
                    io::Error::new(ErrorKind::InvalidData, text)
                };
                let file = io::BufReader::new(fs::File::open(path)?);
                let mut iso = xenia_core::xiso::Xiso::open(file).map_err(error)?;
                raw = iso.read_file(package).map_err(error)?;
            } else {
                use std::io::Read;
                let mut head = [0_u8; 4];
                let mut file = fs::File::open(path)?;
                let got = file.read(&mut head)?;
                let is_package = matches!(&head[..got], b"LIVE" | b"PIRS" | b"CON ");
                let is_xex = &head[..got] == b"XEX2";
                if !is_package && !is_xex && got == 4 {
                    // A disc image (XISO / GDFX): its files are read from it as the title asks;
                    // `default.xex` is the title.
                    if let Ok(mut iso) =
                        xenia_core::xiso::Xiso::open(io::BufReader::new(fs::File::open(path)?))
                    {
                        disc = Some((
                            Arc::new(fs::File::open(path)?),
                            iso.files().into_iter().cloned().collect(),
                        ));
                        let xex = iso.read_file("default.xex").map_err(|e| {
                            io::Error::new(
                                ErrorKind::InvalidData,
                                format!("XISO default.xex: {e:?}"),
                            )
                        })?;
                        raw = xex;
                    }
                }
            }
            if raw.is_empty() {
                raw = fs::read(path)?;
            }
            // A retail XBLA / Games on Demand package (STFS) is accepted in place of the XEX:
            // its `default.xex` is the title and its files are mounted at `game:\`.
            let bytes = if matches!(raw.get(..4), Some(b"LIVE" | b"PIRS" | b"CON ")) {
                let stfs_error = |error: xenia_core::stfs::StfsError| {
                    io::Error::new(ErrorKind::InvalidData, format!("STFS package: {error:?}"))
                };
                let package = xenia_core::stfs::StfsPackage::parse(&raw).map_err(stfs_error)?;
                for (relative, index) in package.files() {
                    stfs_files.push((
                        format!("game:\\{relative}"),
                        package.read_entry(index).map_err(stfs_error)?,
                    ));
                }
                package.read_file("default.xex").map_err(stfs_error)?
            } else {
                raw
            };
            if bytes.len() > 64 * 1024 * 1024 {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "XEX probe input exceeds 64 MiB limit",
                )
                .into());
            }
            let mut image = load_xex2_image_with_keys(&bytes, &xex_keys)?;
            if let Ok(path) = std::env::var("XENIA_PROBE_DUMP_IMAGE") {
                // Analysis aid: the decoded PE image (load base 0x82000000), for disassembly.
                fs::write(path, &image.image)?;
            }
            if skip_xsdk_sbrk_log {
                // Diagnostic experiment only. The public xsdk sbrk.c logs
                // after reserve but before initializing heap_base; vsnprintf
                // then reenters sbrk and recursively reserves more memory.
                // Preserve normal guest execution unless explicitly requested.
                const LOG_CALL: u32 = 0x8238_D600;
                const ORIGINAL: u32 = 0x4BFB_2571;
                const PPC_NOP: u32 = 0x6000_0000;
                let offset = LOG_CALL
                    .checked_sub(image.layout.load_base)
                    .ok_or_else(|| io::Error::other("xsdk diagnostic: invalid load base"))?
                    as usize;
                let opcode = image
                    .image
                    .get_mut(offset..offset + 4)
                    .ok_or_else(|| io::Error::other("xsdk diagnostic: call outside image"))?;
                if u32::from_be_bytes(opcode.try_into().expect("4-byte opcode")) != ORIGINAL {
                    return Err(io::Error::other("xsdk diagnostic: expected call not found").into());
                }
                opcode.copy_from_slice(&PPC_NOP.to_be_bytes());
                println!("probe-title: DIAGNOSTIC ONLY skipped xsdk sbrk bootstrap logging call");
            }
            println!(
                "probe-title: XEX image decoded; {} bytes",
                image.image.len()
            );
            let runtime = KernelRuntime::new()
                .map_err(|error| io::Error::other(format!("kernel setup: {error:?}")))?;
            runtime.set_module_keys(&xex_keys);
            if lenient_exports {
                runtime
                    .answer_missing_exports()
                    .map_err(|error| io::Error::other(format!("kernel setup: {error:?}")))?;
            }
            if jit {
                runtime.enable_jit();
                let title = image.execution_info.map_or(0, |info| info.title_id);
                if let Some(cache) = cache_directory().filter(|_| content_dir.is_some()) {
                    let name = format!("xenia-rust/code/{title:08X}");
                    runtime.keep_recompiled_code(cache.join(name));
                }
            } else {
                // Tracing every write needs the interpreter.
                runtime
                    .guest_gpu_state()
                    .enable_guest_physical_cpu_write_trace();
            }
            runtime.set_display_interrupts_enabled(diagnostic_display_interrupts);
            runtime.set_audio_callbacks_enabled(diagnostic_audio_callbacks || audio);
            #[cfg(target_os = "linux")]
            let audio_output = audio
                .then(xenia_core::audio_output::AudioOutput::open)
                .and_then(|output| {
                    output
                        .inspect_err(|error| eprintln!("probe-title: no sound: {error}"))
                        .ok()
                });
            // XENIA_AUDIO_DUMP=FILE writes what the title submits: f32le, six channels, 48 kHz.
            let mut audio_dump = env::var_os("XENIA_AUDIO_DUMP")
                .map(std::fs::File::create)
                .transpose()?;
            runtime.set_deterministic_interrupts(diagnostic_deterministic);
            // XENIA_PROBE_NO_STICKY=1 lets threads migrate between hardware threads each quantum.
            runtime.set_sticky_cpu_assignment(
                diagnostic_all_cpus && std::env::var_os("XENIA_PROBE_NO_STICKY").is_none(),
            );
            runtime.set_cooperative_waits(diagnostic_all_cpus);
            let mut cpu_cursor: usize = 0;
            let mut content = content_dir
                .map(|directory| {
                    let title = image.execution_info.map_or(0, |info| info.title_id);
                    content_store::ContentStore::open(directory.into(), title, &runtime)
                })
                .transpose()?;
            if !stfs_files.is_empty() {
                let count = stfs_files.len();
                for (guest_path, contents) in stfs_files {
                    runtime
                        .mount_guest_virtual_file(&guest_path, contents)
                        .map_err(|status| {
                            io::Error::new(
                                ErrorKind::InvalidInput,
                                format!("cannot mount {guest_path}: status 0x{status:08X}"),
                            )
                        })?;
                }
                println!("probe-title: mounted {count} file(s) from the package/disc at game:\\");
            }
            if let Some((image, files)) = disc {
                for entry in &files {
                    let guest_path = format!("game:\\{}", entry.path.to_ascii_lowercase());
                    runtime
                        .mount_guest_host_range(
                            &guest_path,
                            Arc::clone(&image),
                            entry.offset,
                            entry.length,
                        )
                        .map_err(|status| {
                            io::Error::new(
                                ErrorKind::InvalidInput,
                                format!("cannot mount {guest_path}: status 0x{status:08X}"),
                            )
                        })?;
                }
                println!(
                    "probe-title: mounted {} file(s) of the disc image at game:\\",
                    files.len()
                );
            }
            if let Some(directory) = &game_dir {
                let mounted = mount_game_directory(&runtime, std::path::Path::new(directory))?;
                println!(
                    "probe-title: mounted {mounted} file(s) from the host directory at game:\\ (read-only copy)"
                );
            }
            if let Some(gamertag) = profile {
                // Offline XUIDs start with 0xE; it only has to stay the same between runs,
                // because saved games are filed under it.
                runtime.set_user_profile(Some(xenia_core::kernel::UserProfile {
                    gamertag: gamertag.chars().take(15).collect(),
                    xuid: 0xE000_0000_0000_0001,
                }));
            }
            if !diagnostic_deterministic {
                runtime.use_host_time_zone();
            }
            if press_back_at.is_some() || virtual_gamepad {
                // Controller 0 present with no buttons (until the scripted press, if any). Titles
                // that find no pad connected stop at a "reconnect controller" screen or quit.
                runtime.set_gamepad_buttons(Some(0));
            }
            let screen = Arc::new(message_box::MessageBoxScreen::default());
            let host_input = host_input::HostInput::new(runtime.gamepad(), Arc::clone(&screen));
            if renderer && virtual_gamepad {
                runtime.show_message_boxes();
            }
            let input_script = host_input::InputScript::from_environment();
            let window_closed = Arc::new(AtomicBool::new(false));
            if renderer && diagnostic_gpu_present {
                host_input.watch_joystick()?;
            }
            if let Some(script) = poll_script {
                runtime.set_gamepad_poll_script(script);
            }
            if poll_clock {
                // 49.875 MHz time base at 60 polls per second, like Canary's guest tick rate.
                runtime.enable_gamepad_poll_clock(49_875_000 / 60);
            }
            if diagnostic_gpu_present && !diagnostic_gpu_vulkan {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "--diagnostic-gpu-present requires --diagnostic-gpu-vulkan",
                )
                .into());
            }
            // Pre-title boundary: runtime exists, but no guest XEX has run.
            // Direct bank sampling does not create synthetic guest MMIO reads.
            let initial_scanout = runtime.guest_gpu_state().scanout_register_baseline();
            println!(
                "probe-title: M3 runtime display profile viewport=0x{:08X} surface=0x{:08X} pitch={} lut=0x{:08X} flip=0x{:08X} paired_surface=0x{:08X} firmware_boot_verified=false",
                initial_scanout[0],
                initial_scanout[1],
                initial_scanout[2],
                initial_scanout[3],
                initial_scanout[4],
                initial_scanout[5],
            );
            // Opt-in authentic PM4 Vulkan attempt. This is a guest renderer,
            // not a diagnostic fabricated RT; all unsupported operations must
            // remain pending with RPTR/fence unchanged. No software fallback.
            let mut bridge_handle: Option<
                Arc<xenia_vulkan::gpu_draw_bridge::SynchronizedVulkanDrawBackend>,
            > = None;
            if renderer {
                // The general renderer replaces the proven per-draw paths.
                let sink: Option<xenia_vulkan::renderer::backend::FrameSink> =
                    if diagnostic_gpu_present {
                        #[cfg(target_os = "linux")]
                        {
                            let keys = Arc::clone(&host_input);
                            let closed = Arc::clone(&window_closed);
                            let window = xenia_vulkan::game_window::GameWindow::open(
                                (1280, 720),
                                "Xenia Rust",
                                screen.clone(),
                                move |pad| keys.set(host_input::Source::Keyboard, pad),
                                move || closed.store(true, Ordering::Relaxed),
                            )
                            .map_err(io::Error::other)?;
                            Some(Box::new(move |frame| window.show(frame)))
                        }
                        #[cfg(not(target_os = "linux"))]
                        None
                    } else {
                        None
                    };
                let backend =
                    xenia_vulkan::renderer::backend::RendererBackend::new(sink, screen.clone())
                        .map_err(io::Error::other)?;
                println!("probe-title: renderer device={:?}", backend.device_name());
                runtime
                    .guest_gpu_state()
                    .set_draw_backend(Some(Arc::new(backend)));
            } else if diagnostic_gpu_vulkan {
                let backend = xenia_vulkan::VulkanBackend::new()?;
                let device = backend.device_info();
                println!(
                    "probe-title: gpu Vulkan backend attached device={:?} vendor=0x{:04X} device=0x{:04X}",
                    device.name, device.vendor_id, device.device_id,
                );
                let draw_backend = if diagnostic_gpu_present {
                    #[cfg(target_os = "linux")]
                    {
                        let presenter =
                            xenia_vulkan::present_xlib::XlibVulkanPresenterService::new(
                                640,
                                480,
                                "Xenia Rust — Guest frame presentation",
                            )
                            .map_err(io::Error::other)?;
                        println!("probe-title: Linux Vulkan guest presentation enabled at 640x480");
                        Arc::new(
                            xenia_vulkan::gpu_draw_bridge::SynchronizedVulkanDrawBackend::new_with_presenter(
                                backend,
                                presenter,
                            ),
                        )
                    }
                    #[cfg(not(target_os = "linux"))]
                    {
                        return Err(io::Error::new(
                            ErrorKind::Unsupported,
                            "guest presentation is currently supported on Linux only",
                        )
                        .into());
                    }
                } else {
                    Arc::new(
                        xenia_vulkan::gpu_draw_bridge::SynchronizedVulkanDrawBackend::new(backend),
                    )
                };
                bridge_handle = Some(Arc::clone(&draw_backend));
                runtime
                    .guest_gpu_state()
                    .set_draw_backend(Some(draw_backend));
            }
            // Populate the backed xboxkrnl title globals before import patching.
            runtime
                .set_loaded_title_identity(path)
                .map_err(|error| io::Error::other(format!("title identity: {error:?}")))?;
            if let Some(info) = image.execution_info {
                runtime
                    .set_execution_info(info)
                    .map_err(|error| io::Error::other(format!("execution info: {error:?}")))?;
                println!(
                    "probe-title: execution info title_id=0x{:08X} media_id=0x{:08X} version=0x{:08X}",
                    info.title_id, info.media_id, info.version
                );
            }
            let mut missing_exports = BTreeSet::new();
            let mut missing_variable_backings = BTreeSet::new();
            if let Some(imports) = &image.imports {
                for library in &imports.libraries {
                    for record in &library.records {
                        let offset = record
                            .checked_sub(image.layout.load_base)
                            .map(|offset| offset as usize);
                        let Some(raw) = offset
                            .and_then(|offset| image.image.get(offset..offset.saturating_add(4)))
                        else {
                            continue;
                        };
                        if raw.len() != 4 {
                            continue;
                        }
                        let word = u32::from_be_bytes(raw.try_into().expect("four-byte slice"));
                        let ordinal = (word & 0xFFFF) as u16;
                        match runtime
                            .modules
                            .resolve(&library.name, &KernelImportSymbol::Ordinal(ordinal))
                        {
                            Err(_) => {
                                missing_exports.insert((library.name.clone(), ordinal));
                            }
                            Ok(export)
                                if (word >> 24) == 0
                                    && export.kind == KernelExportKind::Variable
                                    && runtime
                                        .modules
                                        .resolve_variable_address(&library.name, ordinal)
                                        .is_err() =>
                            {
                                missing_variable_backings.insert((library.name.clone(), ordinal));
                            }
                            Ok(_) => {}
                        }
                    }
                }
            }
            println!(
                "probe-title: unresolved unique kernel imports={}",
                missing_exports.len()
            );
            for (library, ordinal) in missing_exports.iter().take(20) {
                println!("probe-title: missing export {library} ordinal=0x{ordinal:04X}");
            }
            println!(
                "probe-title: unbacked kernel variables={}",
                missing_variable_backings.len()
            );
            for (library, ordinal) in missing_variable_backings.iter().take(20) {
                println!("probe-title: missing variable backing {library} ordinal=0x{ordinal:04X}");
            }
            let boot = runtime
                .load_xex_process(0xCAFE, &image)
                .map_err(|error| io::Error::other(format!("process initialization: {error}")))?;
            println!(
                "probe-title: process initialized; imports={}, entry=0x{:08X}",
                boot.imports.len(),
                image.layout.entry_point
            );
            let mut unimplemented: Vec<(String, u16)> = boot
                .imports
                .iter()
                .filter(|import| import.variable_address.is_none() && !import.implemented)
                .map(|import| (import.library_name.clone(), import.ordinal))
                .collect();
            unimplemented.sort();
            unimplemented.dedup();
            println!(
                "probe-title: imported functions without a handler={}",
                unimplemented.len()
            );
            for (library, ordinal) in &unimplemented {
                println!("probe-title: no handler {library} ordinal=0x{ordinal:04X}");
            }
            println!(
                "probe-title: XEX requested stack=0x{:X}",
                image
                    .header
                    .optional_header_value(0x0002_0200)
                    .unwrap_or(0x1_0000)
            );
            let mut interpreter = PpcInterpreter::default();
            let quantum = runtime
                .run_guest_quantum(0, &mut interpreter, 1, |_, _| Err(STATUS_NOT_SUPPORTED))
                .map_err(|error| io::Error::other(format!("first guest quantum: {error:?}")))?
                .ok_or_else(|| io::Error::other("first guest quantum: no scheduled thread"))?;
            if quantum.0 != boot.main_thread_id || quantum.1 != 1 {
                return Err(io::Error::other("first guest quantum: unexpected thread").into());
            }
            println!(
                "probe-title: first guest instruction completed; pc=0x{:08X}, gpr3=0x{:016X}",
                interpreter.state.pc, interpreter.state.gpr[3]
            );
            // This intentionally remains a bounded diagnostic, not an app
            // event loop or a claim that the title reached its main menu.
            let mut quanta_completed = 1_usize;
            let mut next_progress = 100_000_usize;
            // Viewing aid: XENIA_PROBE_SWAP_DIR=dir and XENIA_PROBE_SWAP_RANGE=lo,hi write the frame
            // of every XE_SWAP whose 1-based count is in [lo, hi] as dir/swap_N.ppm, sampled
            // every ~1M instructions (a swap period is ~16-45M, so none is missed).
            let swap_dump = std::env::var("XENIA_PROBE_SWAP_DIR").ok().and_then(|dir| {
                let range = std::env::var("XENIA_PROBE_SWAP_RANGE").ok()?;
                let (lo, hi) = range.split_once(',')?;
                Some((dir, lo.parse::<u64>().ok()?, hi.parse::<u64>().ok()?))
            });
            let mut swap_dump_next = 0_usize;
            let mut swap_dumped_count = 0_u64;
            println!("probe-title: diagnostic instruction budget={instruction_limit}");
            println!("probe-title: quantum policy single_step_startup=100000 batch_budget=8192");
            let mut stop_reason = "instruction_limit";
            let mut seen_syscalls = BTreeSet::new();
            // Analysis aid: XENIA_PROBE_TRACE_ORDINAL=0x00FD,20 prints the arguments of the first 20
            // xboxkrnl calls of that ordinal.
            let trace_ordinal: Option<(u16, usize)> = std::env::var("XENIA_PROBE_TRACE_ORDINAL")
                .ok()
                .and_then(|value| {
                    let (ordinal, limit) = value.split_once(',')?;
                    Some((
                        u16::from_str_radix(ordinal.trim_start_matches("0x"), 16).ok()?,
                        limit.parse().ok()?,
                    ))
                });
            let mut trace_ordinal_shown = 0_usize;
            // Imported functions by the address of their stub, with the calls made so far.
            let mut import_calls: std::collections::HashMap<u32, (usize, u64)> = boot
                .imports
                .iter()
                .enumerate()
                .filter(|(_, import)| import.variable_address.is_none())
                .map(|(index, import)| (import.record_address, (index, 0)))
                .collect();
            let mut seen_syscall_results = BTreeSet::new();
            let mut allocation_calls = 0_usize;
            let mut trace_after_reserve = 0_usize;
            let mut lowest_stack_pointer = interpreter.state.gpr[1];
            let mut recent_steps = VecDeque::<(u32, u64, u64)>::with_capacity(32);
            // Opt-in, side-effect-free samples for comparing long running
            // guest control flow on Windows and Linux. Two fixed checkpoints
            // avoid a trace biased by wall-clock or random guest behavior.
            let mut hot_trace_remaining = 0_usize;
            // Stall diagnostics: when two consecutive progress checkpoints
            // report the same PC and SP, print the guest back-chain once per
            // distinct return-address chain and, with the hot-loop trace,
            // capture one bounded single-step window. No guest PC is
            // hard-coded, so title-specific waits are identified by evidence.
            let mut last_checkpoint: Option<(u32, u64)> = None;
            let mut stall_keys = BTreeSet::<Vec<u32>>::new();
            let mut stall_windows = 0_usize;
            let mut hot_pc_pages = BTreeMap::<u32, u32>::new();
            // Trace specific, observed guest control-flow entries. Sampling is
            // logarithmic so a runaway recursion does not flood CI logs.
            let reentry_pcs = [
                0x8234_5104_u32,
                0x8234_5370,
                0x8235_CB48,
                0x8235_D4A0,
                0x8238_D600,
            ];
            let mut reentry_hits = [0_usize; 5];
            let mut swap_seen = false;
            if renderer && jit {
                runtime.start_gpu_command_thread(boot.process_id)?;
            }
            // Guest hardware threads run side by side, unless XENIA_ONE_CPU is set or a diagnostic
            // needs them to take turns.
            let parallel_wanted = jit
                && diagnostic_all_cpus
                && !trace_hot_loop
                && !trace_xsdk_reentry
                && std::env::var_os("XENIA_ONE_CPU").is_none();
            let gpu_state = runtime.guest_gpu_state();
            let mut audio_until: Option<std::time::Instant> = None;
            let mut parallel: Option<ParallelCpus> = None;
            let mut freeze_watch = freeze::FreezeWatch::new();
            let mut live_input = host_input::LiveInput::from_environment();
            while quanta_completed < instruction_limit {
                if window_closed.load(Ordering::Relaxed) {
                    println!("probe-title: window closed at instructions={quanta_completed}");
                    break;
                }
                if runtime.next_title().is_some() {
                    stop_reason = "next_title";
                    break;
                }
                if let Some(content) = &mut content {
                    content.poll(&runtime)?;
                }
                if audio {
                    for frame in runtime.take_audio_frames() {
                        // How long the sound would have stopped with 100 ms of it in reserve.
                        let now = std::time::Instant::now();
                        let length = std::time::Duration::from_nanos(5_333_333);
                        let empty = audio_until.unwrap_or(now);
                        if empty < now {
                            xenia_core::stall::note("silence", 0, now - empty);
                            audio_until = Some(now + std::time::Duration::from_millis(100));
                        } else {
                            let most = now + std::time::Duration::from_millis(100);
                            audio_until = Some((empty + length).min(most));
                        }
                        #[cfg(target_os = "linux")]
                        if let Some(output) = &audio_output {
                            output.play(&frame);
                        }
                        if let Some(file) = &mut audio_dump {
                            let bytes: Vec<u8> =
                                frame.iter().flat_map(|value| value.to_le_bytes()).collect();
                            io::Write::write_all(file, &bytes)?;
                        }
                    }
                }
                if jit && freeze_watch.is_due(gpu_state.observed_swap_requests()) {
                    freeze_watch.report(&runtime, boot.process_id, boot.main_thread_id);
                }
                if let Some(answer) = screen.take_answer() {
                    runtime.answer_message_box(answer);
                }
                if !screen.is_open()
                    && let Some(contents) = runtime.message_box()
                {
                    screen.open(contents);
                    host_input.refresh();
                }
                if let Some(live) = &mut live_input {
                    if let Some(input) = live.poll() {
                        host_input.set(host_input::Source::Script, input);
                    }
                } else if let Some(script) = &input_script {
                    let swaps = gpu_state.observed_swap_requests();
                    host_input.set(host_input::Source::Script, script.at(swaps));
                }
                if let Some(extra) = stop_after_swap
                    && !swap_seen
                    && gpu_state.observed_swap_requests() > 0
                {
                    swap_seen = true;
                    instruction_limit = instruction_limit.min(quanta_completed + extra);
                    println!(
                        "probe-title: first swap observed at instructions={quanta_completed}; stopping at {instruction_limit}"
                    );
                }
                if parallel_wanted && parallel.is_none() && quanta_completed >= 100_000 {
                    parallel = Some(ParallelCpus::start(
                        &runtime,
                        boot.imports
                            .iter()
                            .filter(|import| import.variable_address.is_none())
                            .map(|import| (import.record_address, import.syscall_id)),
                    )?);
                }
                let quantum_budget =
                    if quanta_completed < 100_000 || (trace_hot_loop && hot_trace_remaining > 0) {
                        1
                    } else {
                        (if jit { 200_000 } else { 8192 }).min(instruction_limit - quanta_completed)
                    };
                lowest_stack_pointer = lowest_stack_pointer.min(interpreter.state.gpr[1]);
                if press_back_at.is_some_and(|at| quanta_completed >= at) {
                    // Buttons (default XINPUT_GAMEPAD_BACK), injected once at a fixed instruction count.
                    runtime.set_gamepad_buttons(Some(press_mask));
                    if press_mask == 0x0020 {
                        println!(
                            "probe-title: injected gamepad BACK at instructions={quanta_completed}"
                        );
                    } else {
                        println!(
                            "probe-title: injected gamepad buttons {press_mask:#06x} at instructions={quanta_completed}"
                        );
                    }
                    press_back_at = None;
                }
                if let Some(period) = pulse_every
                    && press_back_at.is_none()
                {
                    let (next, pressed) =
                        *pulse_next.get_or_insert((quanta_completed + period, true));
                    if quanta_completed >= next {
                        let now_pressed = !pressed;
                        runtime.set_gamepad_buttons(Some(if now_pressed { press_mask } else { 0 }));
                        pulse_next = Some((next + period, now_pressed));
                    }
                }
                if release_at.is_some_and(|at| quanta_completed >= at && press_back_at.is_none()) {
                    runtime.set_gamepad_buttons(Some(0));
                    println!(
                        "probe-title: released gamepad buttons at instructions={quanta_completed}"
                    );
                    release_at = None;
                }
                if let Some((dir, lo, hi)) = swap_dump.as_ref()
                    && quanta_completed >= swap_dump_next
                {
                    swap_dump_next = quanta_completed + 1_000_000;
                    let progress = runtime.guest_gpu_state().command_progress();
                    let count = progress.observed_swap_requests_total;
                    if count != swap_dumped_count && (*lo..=*hi).contains(&count) {
                        swap_dumped_count = count;
                        {
                            let ticks = xenia_core::cpu::POLL_CLOCK_TICKS
                                .load(std::sync::atomic::Ordering::Relaxed);
                            let polls = if ticks == xenia_core::cpu::POLL_CLOCK_OFF {
                                0
                            } else {
                                ticks / (49_875_000 / 60)
                            };
                            println!("probe-title: XRSWAP n={count} polls={polls}");
                        }
                        if let Some(request) = progress.last_swap_request {
                            let read_word = |physical: u32| {
                                physical.checked_add(0xA000_0000).and_then(|address| {
                                    runtime
                                        .processes
                                        .read_memory(boot.process_id, GuestAddress(address))
                                        .ok()
                                })
                            };
                            if let Ok(frame) =
                                xenia_core::read_guest_swap_frame_rgba8(&request, read_word)
                            {
                                let mut ppm =
                                    format!("P6\n{} {}\n255\n", frame.width, frame.height)
                                        .into_bytes();
                                for pixel in frame.pixels_rgba8.chunks_exact(4) {
                                    ppm.extend_from_slice(&pixel[..3]);
                                }
                                let _ = fs::write(format!("{dir}/swap_{count}.ppm"), ppm);
                            }
                        }
                    } else if count != swap_dumped_count && count > *hi {
                        swap_dumped_count = count;
                    }
                }
                if quanta_completed >= next_progress {
                    println!(
                        "probe-title: progress instructions={}, pc=0x{:08X}, sp=0x{:016X}, lowest_sp=0x{:016X}",
                        quanta_completed,
                        interpreter.state.pc,
                        interpreter.state.gpr[1],
                        lowest_stack_pointer,
                    );
                    let every = if jit { 100_000_000 } else { 100_000 };
                    next_progress = (quanta_completed / every + 1) * every;
                    let checkpoint = (interpreter.state.pc, interpreter.state.gpr[1]);
                    if last_checkpoint == Some(checkpoint) && stall_keys.len() < 8 {
                        // PPC32 SysV back-chain: [sp] is the caller frame and
                        // the callee's saved LR lives at [caller frame + 4].
                        let mut returns = Vec::new();
                        let mut frame = checkpoint.1 as u32;
                        for _ in 0..6 {
                            let Ok(next) = runtime
                                .processes
                                .read_memory(boot.process_id, GuestAddress(frame))
                            else {
                                break;
                            };
                            if next <= frame {
                                break;
                            }
                            let Ok(ret) = runtime
                                .processes
                                .read_memory(boot.process_id, GuestAddress(next.wrapping_add(4)))
                            else {
                                break;
                            };
                            returns.push(ret);
                            frame = next;
                        }
                        if stall_keys.insert(returns.clone()) {
                            let returns = returns
                                .iter()
                                .map(|ret| format!("0x{ret:08X}"))
                                .collect::<Vec<_>>()
                                .join(",");
                            println!(
                                "probe-title: stall backtrace instructions={quanta_completed} pc=0x{:08X} sp=0x{:08X} lr=0x{:08X} returns=[{returns}]",
                                checkpoint.0, checkpoint.1, interpreter.state.lr,
                            );
                            if trace_hot_loop && stall_windows < 4 && hot_trace_remaining == 0 {
                                stall_windows += 1;
                                hot_trace_remaining = std::env::var("XENIA_HOTTRACE_WINDOW")
                                    .ok()
                                    .and_then(|value| value.parse().ok())
                                    .unwrap_or(128);
                                println!(
                                    "probe-title: hottrace stall window pc=0x{:08X} instructions={quanta_completed}; next {hot_trace_remaining} guest instructions",
                                    checkpoint.0,
                                );
                            }
                        }
                    }
                    last_checkpoint = Some(checkpoint);
                }
                if trace_hot_loop && quantum_budget == 1 {
                    if quanta_completed >= 250_000 && quanta_completed % 32 == 0 {
                        *hot_pc_pages
                            .entry(interpreter.state.pc & !0xFF)
                            .or_default() += 1;
                    }
                    if matches!(
                        quanta_completed,
                        500_000
                            | 800_000
                            | 2_000_000
                            | 4_000_000
                            | 10_000_000
                            | 15_000_000
                            | 20_000_000
                            | 40_000_000
                            | 45_000_000
                    ) {
                        hot_trace_remaining = 96;
                        println!(
                            "probe-title: hottrace checkpoint instructions={quanta_completed}; next 96 guest instructions",
                        );
                        for (pc, sp, lr) in &recent_steps {
                            println!(
                                "probe-title: hottrace lead-in pc=0x{pc:08X} sp=0x{sp:016X} lr=0x{lr:016X}",
                            );
                        }
                    }
                    if hot_trace_remaining > 0 {
                        let pc = interpreter.state.pc;
                        let opcode = runtime
                            .processes
                            .fetch_instruction(boot.process_id, GuestAddress(pc))
                            .ok();
                        println!(
                            "probe-title: hottrace step={} pc=0x{pc:08X} opcode={opcode:08X?} lr=0x{:016X} ctr=0x{:016X} xer=0x{:016X} cr={:X?} gpr={:X?}",
                            quanta_completed,
                            interpreter.state.lr,
                            interpreter.state.ctr,
                            interpreter.state.xer,
                            interpreter.state.cr,
                            interpreter.state.gpr,
                        );
                        hot_trace_remaining -= 1;
                    }
                }
                if (0x100..=0x1600).contains(&interpreter.state.pc)
                    && interpreter.state.pc % 0x100 == 0
                {
                    println!(
                        "probe-title: architectural exception pc=0x{:08X}, srr0=0x{:08X}, srr1=0x{:016X}, dar=0x{:08X}, dsisr=0x{:08X}, sp=0x{:016X}, gpr3=0x{:016X}, gpr4=0x{:016X}",
                        interpreter.state.pc,
                        interpreter.state.srr0,
                        interpreter.state.srr1,
                        interpreter.state.dar,
                        interpreter.state.dsisr,
                        interpreter.state.gpr[1],
                        interpreter.state.gpr[3],
                        interpreter.state.gpr[4],
                    );
                    println!(
                        "probe-title: architectural exception registers r5-r12={:X?} r24-r31={:X?} ctr=0x{:X} lr=0x{:X}",
                        &interpreter.state.gpr[5..13],
                        &interpreter.state.gpr[24..32],
                        interpreter.state.ctr,
                        interpreter.state.lr
                    );
                    {
                        // Back-chain walk (PPC32 ABI: caller frame at *(sp), its saved LR at
                        // *(caller_sp - 8)), so the failing call can be traced to its callers.
                        let read = |address: u32| {
                            runtime
                                .processes
                                .read_guest_bytes(boot.process_id, GuestAddress(address), 4)
                                .ok()
                                .map(|b| u32::from_be_bytes(b.try_into().unwrap()))
                        };
                        let mut frame = interpreter.state.gpr[1] as u32;
                        let mut chain = Vec::new();
                        for _ in 0..12 {
                            let Some(next) = read(frame) else { break };
                            if next <= frame || next == 0 {
                                break;
                            }
                            let Some(saved_lr) = read(next.wrapping_sub(8)) else {
                                break;
                            };
                            chain.push(format!("0x{saved_lr:08X}"));
                            frame = next;
                        }
                        println!(
                            "probe-title: architectural exception call chain: {}",
                            chain.join(" <- ")
                        );
                        {
                            let ring = xenia_core::kernel::dump_pc_ring();
                            if !ring.is_empty() {
                                let text: Vec<String> =
                                    ring.iter().map(|pc| format!("{pc:08X}")).collect();
                                println!("probe-title: pc ring (oldest first): {}", text.join(" "));
                            }
                        }
                        println!(
                            "probe-title: architectural exception dar region: {:?}",
                            runtime
                                .processes
                                .query_memory(boot.process_id, GuestAddress(interpreter.state.dar))
                        );
                    }
                    if let Some(offset) = interpreter
                        .state
                        .srr0
                        .checked_sub(u64::from(image.layout.load_base))
                        .map(|offset| offset as usize)
                    {
                        if let Some(word) = image.image.get(offset..offset.saturating_add(4)) {
                            if word.len() == 4 {
                                println!(
                                    "probe-title: faulting guest opcode=0x{:08X}",
                                    u32::from_be_bytes(word.try_into().unwrap())
                                );
                            }
                        }
                    }
                    for (pc, sp, lr) in recent_steps.iter() {
                        let opcode = pc
                            .checked_sub(image.layout.load_base)
                            .and_then(|offset| {
                                image.image.get(offset as usize..offset as usize + 4)
                            })
                            .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
                            .unwrap_or(0);
                        println!(
                            "probe-title: preceding pc=0x{pc:08X}, opcode=0x{opcode:08X}, sp=0x{sp:016X}, lr=0x{lr:016X}"
                        );
                    }
                    if let Some(path) = env::var_os("XENIA_PROBE_FAILURE_DUMP")
                        && let Some(memory) = runtime.processes.flat_memory(boot.process_id)
                    {
                        dump_low_memory(path.as_ref(), &memory)?;
                    }
                    stop_reason = "architectural_exception";
                    break;
                }
                if recent_steps.len() == 32 {
                    recent_steps.pop_front();
                }
                recent_steps.push_back((
                    interpreter.state.pc,
                    interpreter.state.gpr[1],
                    interpreter.state.lr,
                ));
                if interpreter.state.pc == 0x8238_D600 && allocation_calls <= 2 {
                    let format_address = interpreter.state.gpr[3] as u32;
                    if let Ok(bytes) = runtime.processes.read_guest_bytes(
                        boot.process_id,
                        GuestAddress(format_address),
                        160,
                    ) {
                        let terminator = bytes
                            .iter()
                            .position(|byte| *byte == 0)
                            .unwrap_or(bytes.len());
                        println!(
                            "probe-title: allocator logging format at 0x{format_address:08X}: {:?}",
                            String::from_utf8_lossy(&bytes[..terminator]),
                        );
                    }
                }
                if trace_xsdk_reentry && quantum_budget == 1 {
                    let pc = interpreter.state.pc;
                    if matches!(pc, 0x8234_3CF0 | 0x8234_52D0 | 0x8234_52D8) {
                        let key_pointer = interpreter.state.gpr[10] as u32;
                        let key_read_address =
                            (interpreter.state.gpr[30] as u32).wrapping_add(0xFFFF_CF08);
                        let key_at_store = runtime
                            .processes
                            .read_memory(boot.process_id, GuestAddress(key_pointer))
                            .ok();
                        let key_at_read = runtime
                            .processes
                            .read_memory(boot.process_id, GuestAddress(key_read_address))
                            .ok();
                        println!(
                            "probe-title: xsdk TLS key instruction pc=0x{pc:08X} r3=0x{:08X} r9=0x{:08X} r10=0x{key_pointer:08X} r30=0x{:08X} key_read=0x{key_read_address:08X} stored_value={key_at_store:?} read_value={key_at_read:?}",
                            interpreter.state.gpr[3] as u32,
                            interpreter.state.gpr[9] as u32,
                            interpreter.state.gpr[30] as u32,
                        );
                    }
                    if let Some(index) = reentry_pcs.iter().position(|entry| *entry == pc) {
                        reentry_hits[index] += 1;
                        let hits = reentry_hits[index];
                        if hits <= 3 || hits.is_power_of_two() {
                            println!(
                                "probe-title: xsdk reentry pc=0x{pc:08X} hits={hits} instructions={quanta_completed} sp=0x{:08X} lr=0x{:08X} r3=0x{:08X} r4=0x{:08X} r13=0x{:08X}",
                                interpreter.state.gpr[1] as u32,
                                interpreter.state.lr as u32,
                                interpreter.state.gpr[3] as u32,
                                interpreter.state.gpr[4] as u32,
                                interpreter.state.gpr[13] as u32,
                            );
                        }
                        if hits == 1 && pc == 0x8235_D4A0 {
                            // The PPC instruction at this entry loads this
                            // observed constant into r3. Dump the bytes to
                            // distinguish a format string from TLS state.
                            let address = 0x8239_CEB4;
                            if let Ok(bytes) = runtime.processes.read_guest_bytes(
                                boot.process_id,
                                GuestAddress(address),
                                128,
                            ) {
                                let end = bytes
                                    .iter()
                                    .position(|byte| *byte == 0)
                                    .unwrap_or(bytes.len());
                                println!(
                                    "probe-title: xsdk reentry static string at 0x{address:08X}: {:?}",
                                    String::from_utf8_lossy(&bytes[..end]),
                                );
                            }
                        }
                    }
                }
                if trace_after_reserve > 0 && quantum_budget == 1 {
                    let pc = interpreter.state.pc;
                    let instruction = runtime
                        .processes
                        .fetch_instruction(boot.process_id, GuestAddress(pc))
                        .ok();
                    println!(
                        "probe-title: post-reserve pc=0x{pc:08X} op={instruction:08X?} lr=0x{:08X} sp=0x{:08X} r3=0x{:08X} r4=0x{:08X} r5=0x{:08X}",
                        interpreter.state.lr as u32,
                        interpreter.state.gpr[1] as u32,
                        interpreter.state.gpr[3] as u32,
                        interpreter.state.gpr[4] as u32,
                        interpreter.state.gpr[5] as u32
                    );
                    trace_after_reserve -= 1;
                }
                let mut completed_syscall = None;
                let call_registers = interpreter.state.gpr;
                let call_lr = interpreter.state.lr;
                let mut resolve = |pc: u32, level: u8| {
                    if level == 2 {
                        if let Some((index, calls)) = import_calls.get_mut(&pc) {
                            let import = &boot.imports[*index];
                            *calls += 1;
                            // Everything below reports first calls or is for a trace.
                            if *calls > 1
                                && import.implemented
                                && quantum_budget > 1
                                && trace_ordinal.is_none()
                                && !trace_xsdk_reentry
                            {
                                return Ok(import.syscall_id);
                            }
                            if let Some((wanted, limit)) = &trace_ordinal
                                && import.library_name.eq_ignore_ascii_case("xboxkrnl.exe")
                                && import.ordinal == *wanted
                                && trace_ordinal_shown < *limit
                            {
                                trace_ordinal_shown += 1;
                                println!(
                                    "probe-title: trace ordinal=0x{:04X} pc=0x{pc:08X} lr=0x{:08X} r3-r7={:X?}",
                                    import.ordinal,
                                    call_lr as u32,
                                    &call_registers[3..8]
                                );
                            }
                            if seen_syscalls.insert((import.library_name.clone(), import.ordinal)) {
                                println!(
                                    "probe-title: syscall LEV2 at pc=0x{pc:08X}; library={}, ordinal=0x{:04X}, implemented={}, id={}",
                                    import.library_name,
                                    import.ordinal,
                                    import.implemented,
                                    import.syscall_id
                                );
                                if quantum_budget == 1 {
                                    println!(
                                        "probe-title: first call guest r3-r10={:X?}",
                                        &call_registers[3..11]
                                    );
                                }
                            }
                            if trace_xsdk_reentry
                                && import.library_name.eq_ignore_ascii_case("xboxkrnl.exe")
                                && matches!(import.ordinal, 0x0154 | 0x0155)
                                && seen_syscalls.len() <= 5
                            {
                                println!(
                                    "probe-title: xsdk TLS first dispatch ordinal=0x{:04X} slot=0x{:08X} value=0x{:08X}",
                                    import.ordinal,
                                    call_registers[3] as u32,
                                    call_registers[4] as u32,
                                );
                                for (trace_pc, trace_sp, _) in &recent_steps {
                                    let instruction = runtime
                                        .processes
                                        .fetch_instruction(boot.process_id, GuestAddress(*trace_pc))
                                        .ok();
                                    println!(
                                        "probe-title: xsdk TLS lead-in pc=0x{trace_pc:08X} op={instruction:08X?} sp=0x{trace_sp:08X}",
                                    );
                                }
                            }
                            if import.library_name.eq_ignore_ascii_case("xboxkrnl.exe")
                                && import.ordinal == 0x00CC
                            {
                                allocation_calls += 1;
                                if quantum_budget == 1
                                    && (allocation_calls <= 10 || allocation_calls % 1000 == 0)
                                {
                                    let base = runtime
                                        .processes
                                        .read_memory(
                                            boot.process_id,
                                            GuestAddress(call_registers[3] as u32),
                                        )
                                        .ok();
                                    let size = runtime
                                        .processes
                                        .read_memory(
                                            boot.process_id,
                                            GuestAddress(call_registers[4] as u32),
                                        )
                                        .ok();
                                    println!(
                                        "probe-title: virtual allocation call #{}, pc=0x{:08X}, args={:X?}, requested_base={base:?}, requested_size={size:?}",
                                        allocation_calls,
                                        pc,
                                        &call_registers[3..8]
                                    );
                                }
                            }
                            if import.ordinal == 0x00CC && allocation_calls <= 2 {
                                trace_after_reserve = 110;
                            }
                            if quantum_budget == 1
                                && import.library_name.eq_ignore_ascii_case("xam.xex")
                                && import.ordinal == 0x01A9
                            {
                                println!(
                                    "probe-title: guest requested title termination; pc=0x{pc:08X} lr=0x{:08X} r3=0x{:08X} r4=0x{:08X} r5=0x{:08X}",
                                    call_lr as u32,
                                    call_registers[3] as u32,
                                    call_registers[4] as u32,
                                    call_registers[5] as u32,
                                );
                                for (trace_pc, trace_sp, trace_lr) in &recent_steps {
                                    let instruction = runtime
                                        .processes
                                        .fetch_instruction(boot.process_id, GuestAddress(*trace_pc))
                                        .ok();
                                    println!(
                                        "probe-title: termination lead-in pc=0x{trace_pc:08X} op={instruction:08X?} sp=0x{trace_sp:08X} lr=0x{trace_lr:08X}",
                                    );
                                }
                            }
                            completed_syscall = Some((import.library_name.clone(), import.ordinal));
                            if !import.implemented {
                                println!(
                                    "probe-title: blocked by unimplemented guest export: {} ordinal=0x{:04X} lr=0x{:08X} r3=0x{:08X} r4=0x{:08X} r5=0x{:08X}",
                                    import.library_name,
                                    import.ordinal,
                                    call_lr as u32,
                                    call_registers[3] as u32,
                                    call_registers[4] as u32,
                                    call_registers[5] as u32
                                );
                                if let Some(bytes) =
                                    [96_usize, 32, 8, 4].into_iter().find_map(|length| {
                                        runtime
                                            .processes
                                            .read_guest_bytes(
                                                boot.process_id,
                                                GuestAddress(call_registers[3] as u32),
                                                length,
                                            )
                                            .ok()
                                    })
                                {
                                    let text: String = bytes
                                        .iter()
                                        .take_while(|byte| **byte != 0)
                                        .map(|byte| char::from(*byte))
                                        .collect();
                                    println!("probe-title: first argument as C string: {text:?}");
                                }
                                return Err(STATUS_NOT_SUPPORTED);
                            }
                            return Ok(import.syscall_id);
                        }
                    }
                    if level == 2
                        && let Some(target) = runtime.dynamic_thunk_target(pc)
                    {
                        completed_syscall = Some((target.library_name.clone(), target.ordinal));
                        if !target.implemented {
                            println!(
                                "probe-title: blocked by unimplemented guest export: {} ordinal=0x{:04X} (via XexGetProcedureAddress)",
                                target.library_name, target.ordinal
                            );
                            return Err(STATUS_NOT_SUPPORTED);
                        }
                        return Ok(target.syscall_id);
                    }
                    println!("probe-title: unresolved syscall at pc=0x{pc:08X}, level={level}");
                    Err(STATUS_NOT_SUPPORTED)
                };
                // Without --diagnostic-all-cpus only hardware thread 0 runs (the established
                // single-CPU evidence). With it, the six Xenon hardware threads take turns, so
                // a title that spins a high-priority worker does not starve its other threads.
                let cpu_count: u8 = if diagnostic_all_cpus { 6 } else { 1 };
                let mut outcome = Ok(None);
                if let Some(cpus) = &mut parallel {
                    outcome =
                        match cpus.turn(&runtime, &mut interpreter, quantum_budget, &mut resolve) {
                            Ok(Turn::Ran(thread_id, executed)) => {
                                quanta_completed += executed;
                                let _ = thread_id;
                                continue;
                            }
                            Ok(Turn::Waiting) => continue,
                            Ok(Turn::Idle) => Ok(None),
                            Err(error) => Err(error),
                        };
                }
                for step in 0..if parallel.is_some() { 0 } else { cpu_count } {
                    let cpu = ((cpu_cursor + step as usize) % cpu_count as usize) as u8;
                    outcome = runtime.run_guest_quantum(
                        cpu,
                        &mut interpreter,
                        quantum_budget,
                        &mut resolve,
                    );
                    if !matches!(outcome, Ok(None)) {
                        cpu_cursor = cpu as usize + 1;
                        break;
                    }
                }
                match outcome {
                    Ok(Some((thread_id, executed)))
                        if thread_id == boot.main_thread_id && executed > 0 =>
                    {
                        quanta_completed += executed;
                        if quantum_budget == 1 {
                            if let Some((library, ordinal)) = completed_syscall {
                                let value = interpreter.state.gpr[3] as u32;
                                if seen_syscall_results.len() < 128
                                    && seen_syscall_results.insert((
                                        library.clone(),
                                        ordinal,
                                        value,
                                    ))
                                {
                                    println!(
                                        "probe-title: distinct syscall result library={library}, ordinal=0x{ordinal:04X}, r3=0x{value:08X}"
                                    );
                                }
                            }
                        }
                    }
                    // A secondary guest thread ran: it counts toward the budget like the main one.
                    Ok(Some((_, executed))) if executed > 0 => {
                        quanta_completed += executed;
                    }
                    Ok(None) if jit && runtime.rest_while_parked() => {}
                    Ok(_) => {
                        stop_reason = if runtime
                            .processes
                            .process(boot.process_id)
                            .is_some_and(|process| process.state == GuestProcessState::Terminated)
                        {
                            "guest_process_terminated"
                        } else if runtime
                            .scheduler
                            .thread(boot.main_thread_id)
                            .is_some_and(|thread| thread.state == GuestThreadState::Terminated)
                        {
                            "guest_thread_terminated"
                        } else {
                            "guest_thread_not_runnable"
                        };
                        break;
                    }
                    Err(error) => {
                        println!("probe-title: continuation error: {error:?}");
                        let pc = interpreter.state.pc;
                        let instruction = runtime
                            .processes
                            .fetch_instruction(boot.process_id, GuestAddress(pc))
                            .ok();
                        println!(
                            "probe-title: error context pc=0x{pc:08X} instruction={instruction:08X?} msr=0x{:016X} lr=0x{:016X} ctr=0x{:016X} sp=0x{:016X} r3=0x{:016X} r4=0x{:016X}",
                            interpreter.state.msr,
                            interpreter.state.lr,
                            interpreter.state.ctr,
                            interpreter.state.gpr[1],
                            interpreter.state.gpr[3],
                            interpreter.state.gpr[4],
                        );
                        // The text r3 points at, when it is a readable C string (what a blocked
                        // path/name import was asked for).
                        {
                            let start = interpreter.state.gpr[3] as u32;
                            let mut text = Vec::new();
                            for offset in 0..96_u32 {
                                match runtime.processes.read_guest_bytes(
                                    boot.process_id,
                                    GuestAddress(start.wrapping_add(offset)),
                                    1,
                                ) {
                                    Ok(byte) if byte[0] != 0 => text.push(byte[0]),
                                    _ => break,
                                }
                            }
                            if !text.is_empty() {
                                println!(
                                    "probe-title: error r3 string={:?}",
                                    String::from_utf8_lossy(&text)
                                );
                            }
                        }
                        for (trace_pc, trace_sp, trace_lr) in &recent_steps {
                            let instruction = runtime
                                .processes
                                .fetch_instruction(boot.process_id, GuestAddress(*trace_pc))
                                .ok();
                            println!(
                                "probe-title: error preceding pc=0x{trace_pc:08X} instruction={instruction:08X?} sp=0x{trace_sp:016X} lr=0x{trace_lr:016X}"
                            );
                        }
                        stop_reason = "guest_execution_error";
                        break;
                    }
                }
            }
            if let Some(mut cpus) = parallel.take() {
                cpus.settle(&runtime);
            }
            if trace_hot_loop {
                let mut pages = hot_pc_pages.into_iter().collect::<Vec<_>>();
                pages.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
                for (pc_page, count) in pages.into_iter().take(16) {
                    println!(
                        "probe-title: hottrace pc_page=0x{pc_page:08X} sampled_hits={count} sample_every=32",
                    );
                }
            }
            if let Some(content) = &mut content {
                if let Err(error) = content.save(&runtime) {
                    eprintln!("probe-title: the saved games could not be written: {error}");
                }
            }
            if let Some(package) = runtime.next_title() {
                eprintln!("probe-title: this title starts another: {package}");
                return Err(start_title_on_disc(path, &package).into());
            }
            // XSDK logs to <title>.log inside a virtual Xbox volume.
            // Inspect only the in-memory VFS; never resolve a guest path
            // against the host filesystem.
            let title_name = path.rsplit(['/', '\\']).next().unwrap_or("xsdk.xex");
            let stem = title_name
                .rsplit_once('.')
                .map(|(stem, _)| stem)
                .filter(|stem| !stem.is_empty())
                .unwrap_or("xsdk");
            let log_name = format!("{stem}.log");
            for root in [
                "game:\\",
                "\\Device\\Harddisk0\\Partition1\\",
                "\\Device\\Mass0\\",
                "cache:\\",
            ] {
                let virtual_path = format!("{root}{log_name}");
                if let Some(bytes) = runtime.snapshot_guest_virtual_file(&virtual_path) {
                    println!(
                        "probe-title: guest log path={virtual_path:?} bytes={}",
                        bytes.len()
                    );
                    // Preserve the last messages, including startup failures.
                    let start = bytes.len().saturating_sub(16 * 1024);
                    if start != 0 {
                        println!("probe-title: guest log prefix truncated at byte {start}");
                    }
                    for line in String::from_utf8_lossy(&bytes[start..]).lines() {
                        println!("probe-title: guest log line {line:?}");
                    }
                }
            }
            // GPU diagnosis is read-only. The command processor is not
            // implemented, so this intentionally never updates RPTR/fences.
            let gpu = runtime.guest_gpu_state();
            // Sample these before diagnostic reads to distinguish guest MMIO
            // activity from probe-generated register inspection.
            let display_observations = gpu.display_mmio_observations();
            let engine_requests = gpu.video_engine_requests();
            let engine_samples = gpu.video_engine_register_samples();
            let causal_trace = gpu.display_causal_trace();
            println!(
                "probe-title: M3 causal timeline count={} truncated={} firmware_boot_verified=false",
                causal_trace.events.len(),
                causal_trace.truncated
            );
            for (index, event) in causal_trace.events.iter().enumerate() {
                match event {
                    xenia_core::gpu::DisplayCausalEvent::Mmio {
                        register,
                        value,
                        write,
                    } => println!(
                        "probe-title: M3 causal event index={index} kind=mmio register=0x{register:04X} write={write} value=0x{value:08X}"
                    ),
                    xenia_core::gpu::DisplayCausalEvent::EngineExport(name) => println!(
                        "probe-title: M3 causal event index={index} kind=engine export={name} verified_handoff=false"
                    ),
                }
            }
            println!(
                "probe-title: M3 engine handoff export requests count={} ordered={engine_requests:?} verified_handoff=false",
                engine_requests.len()
            );
            for (index, sample) in engine_samples.iter().enumerate() {
                println!(
                    "probe-title: M3 engine sample index={index} export={} viewport=0x{:08X} surface=0x{:08X} pitch={} lut=0x{:08X} flip=0x{:08X} verified_handoff=false",
                    sample.export,
                    sample.viewport,
                    sample.surface_address,
                    sample.surface_pitch,
                    sample.lut_autofill,
                    sample.flip_control,
                );
            }
            for (register, label) in [
                (0x1961, "viewport"),
                (0x1928, "lut_autofill"),
                (0x183B, "flip_control"),
                (0x1951, "vblank_interrupt_status"),
                (0x194C, "vblank_line_counter"),
                (0x1844, "scanout_surface"),
                (0x1848, "scanout_pitch"),
                (0x184D, "scanout_x_end"),
                (0x184E, "scanout_y_end"),
                (0x0A10, "paired_surface"),
                (0x0A11, "paired_pitch"),
            ] {
                let observed = display_observations
                    .iter()
                    .find(|entry| entry.register == register);
                println!(
                    "probe-title: M3 display mmio register=0x{register:04X} name={label} reads={} writes={} last_read={:?} last_write={:?}",
                    observed.map_or(0, |entry| entry.reads),
                    observed.map_or(0, |entry| entry.writes),
                    observed.and_then(|entry| entry.last_read),
                    observed.and_then(|entry| entry.last_write),
                );
            }
            let snapshot = gpu.snapshot();
            if let Some(ring) = snapshot.ring {
                // Xenos register index, not an absolute byte offset.
                const CP_RB_WPTR: u32 = 0x01C5;
                const MMIO_BASE: u32 = 0x7FC8_0000;
                let write_pointer = gpu
                    .read_mmio_bytes(MMIO_BASE + CP_RB_WPTR * 4, 4)
                    .ok()
                    .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
                    .map(u32::from_be_bytes);
                let read_phys_word = |physical: u32| {
                    physical.checked_add(0xA000_0000).and_then(|address| {
                        runtime
                            .processes
                            .read_memory(boot.process_id, GuestAddress(address))
                            .ok()
                    })
                };
                let read_pointer = snapshot
                    .writeback
                    .and_then(|writeback| read_phys_word(writeback.physical_address));
                let fence = snapshot.writeback.and_then(|writeback| {
                    writeback
                        .physical_address
                        .checked_add(0x20)
                        .and_then(read_phys_word)
                });
                println!(
                    "probe-title: gpu ring physical=0x{:08X} bytes={} write_index={write_pointer:?} read_index={read_pointer:?} fence={fence:?}",
                    ring.physical_base, ring.size_bytes,
                );
                let first_vs = gpu.active_vertex_shader_diagnostic();
                if first_vs.len() == 24 {
                    let translated =
                        xenia_vulkan::xsdk_first_vertex::translate_first_xsdk_vertex(&first_vs);
                    match translated {
                        Ok(spirv) => {
                            let checksum = spirv.iter().fold(0_u64, |hash, &word| {
                                hash.wrapping_mul(0x100000001b3)
                                    .wrapping_add(u64::from(word))
                            });
                            println!(
                                "probe-title: M2 first-vertex translated guest_dwords=24 spirv_dwords={} checksum=0x{:016X} structure={:?} canary_position={:?}",
                                spirv.len(),
                                checksum,
                                xenia_vulkan::spirv_validation::validate_spirv_structure(&spirv),
                                xenia_vulkan::xsdk_first_vertex::first_vertex_export_reference(
                                    &first_vs,
                                )
                                .map(|(_, position)| position)
                            );
                        }
                        Err(reason) => {
                            println!("probe-title: M2 first-vertex rejected reason={reason:?}");
                        }
                    }
                }
                let first_ps = gpu.active_pixel_shader_diagnostic();
                if first_ps.len() == 9 {
                    match xenia_vulkan::xsdk_first_pixel::translate_first_xsdk_pixel(&first_ps) {
                        Ok(spirv) => {
                            let checksum = spirv.iter().fold(0_u64, |hash, &word| {
                                hash.wrapping_mul(0x100000001b3)
                                    .wrapping_add(u64::from(word))
                            });
                            let input = [0x3f80_0000, 0x8000_0000, 0x7fc0_1234, 0xbf00_0000];
                            println!(
                                "probe-title: M2 first-pixel translated guest_dwords=9 spirv_dwords={} checksum=0x{:016X} structure={:?} canary_max_bits={:?}",
                                spirv.len(),
                                checksum,
                                xenia_vulkan::spirv_validation::validate_spirv_structure(&spirv),
                                xenia_vulkan::xsdk_first_pixel::first_pixel_export_reference(
                                    &first_ps, input,
                                )
                            );
                        }
                        Err(reason) => {
                            println!("probe-title: M2 first-pixel rejected reason={reason:?}");
                        }
                    }
                }
                let progress = gpu.command_progress();
                let mut shader_fingerprints = std::collections::BTreeSet::new();
                let mut unsupported_shaders = 0_usize;
                for (sequence, upload) in progress.shader_upload_history.iter().enumerate() {
                    let (stage, words) = match upload.stage {
                        xenia_core::gpu::GpuShaderStage::Vertex => (
                            "vertex",
                            xenia_vulkan::xsdk_first_vertex::translate_first_xsdk_vertex(
                                &upload.microcode,
                            )
                            .ok(),
                        ),
                        xenia_core::gpu::GpuShaderStage::Pixel => (
                            "pixel",
                            xenia_vulkan::xsdk_first_pixel::translate_first_xsdk_pixel(
                                &upload.microcode,
                            )
                            .ok(),
                        ),
                    };
                    let unique = shader_fingerprints.insert((stage, upload.microcode.clone()));
                    if words.is_none() {
                        unsupported_shaders += 1;
                    }
                    println!(
                        "probe-title: M2 shader-upload sequence={} stage={} ring=0x{:08X} rptr={} dwords={} unique={} translated_spirv_dwords={:?}",
                        sequence,
                        stage,
                        upload.ring_physical_base,
                        upload.read_index,
                        upload.microcode.len(),
                        unique,
                        words.as_ref().map(Vec::len)
                    );
                    if words.is_none() {
                        for (i, word) in upload.microcode.iter().enumerate() {
                            println!(
                                "probe-title: M2 unsupported-shader stage={stage} sequence={sequence} word={i} value=0x{word:08X}"
                            );
                        }
                    }
                }
                println!(
                    "probe-title: M2 shader-inventory uploads={} captured={} unique={} unsupported={} truncated={}",
                    progress.shader_uploads_total,
                    progress.shader_upload_history.len(),
                    shader_fingerprints.len(),
                    unsupported_shaders,
                    progress.shader_uploads_truncated
                );
                for commit in &progress.indirect_commit_history {
                    println!(
                        "probe-title: indirect commit base=0x{:08X} dwords={} parent_rptr={}",
                        commit.base, commit.dwords, commit.parent_rptr
                    );
                    for &(address, word) in &commit.event_words {
                        println!(
                            "probe-title: indirect committed event base=0x{:08X} physical=0x{address:08X} value=0x{word:08X}",
                            commit.base
                        );
                    }
                }
                println!(
                    "probe-title: gpu command read_index={} executed_packets={} me_init_words={} vertex_shader_dwords={} pixel_shader_dwords={} stalled={:?}",
                    progress.read_index,
                    progress.packets_executed,
                    progress.micro_engine_words,
                    progress.vertex_shader_dwords,
                    progress.pixel_shader_dwords,
                    progress.stalled,
                );
                println!(
                    "probe-title: gpu XE_SWAP requests_observed={}",
                    progress.observed_swap_requests_total
                );
                if let Some(request) = progress.last_swap_request {
                    println!(
                        "probe-title: gpu XE_SWAP consumed ring=0x{:08X} rptr={} frontbuffer=0x{:08X} extent={}x{}",
                        request.ring_physical_base,
                        request.read_index,
                        request.frontbuffer_physical_address,
                        request.width,
                        request.height
                    );
                    // Viewing aid: the frame the guest asked to swap in, decoded exactly as
                    // the presenter decodes it.
                    if let Ok(path) = std::env::var("XENIA_PROBE_SWAP_PPM") {
                        match xenia_core::read_guest_swap_frame_rgba8(&request, read_phys_word) {
                            Ok(frame) => {
                                let mut ppm =
                                    format!("P6\n{} {}\n255\n", frame.width, frame.height)
                                        .into_bytes();
                                for pixel in frame.pixels_rgba8.chunks_exact(4) {
                                    ppm.extend_from_slice(&pixel[..3]);
                                }
                                let _ = fs::write(&path, ppm);
                            }
                            Err(error) => {
                                println!("probe-title: gpu XE_SWAP frame unreadable: {error:?}");
                            }
                        }
                    }
                }
                println!(
                    "probe-title: gpu indirect context_available={:?} base={:?} dwords={:?} indirect_position={:?} indirect_header={:?}",
                    progress.indirect_context_available,
                    progress.indirect_base.map(|value| format!("0x{value:08X}")),
                    progress.indirect_dwords,
                    progress
                        .indirect_position
                        .map(|(base, offset)| format!("(0x{base:08X}, {offset})")),
                    progress
                        .indirect_header
                        .map(|value| format!("0x{value:08X}")),
                );
                if progress.indirect_words.is_empty()
                    && let Some(base) = progress.indirect_base
                {
                    // The decoder stopped without naming a packet: show the buffer's head.
                    let head: Vec<String> = (0..24_u32)
                        .map(|n| {
                            read_phys_word(base.wrapping_add(n * 4))
                                .map_or("--------".to_owned(), |word| format!("{word:08X}"))
                        })
                        .collect();
                    println!(
                        "probe-title: gpu indirect head at 0x{base:08X}: {}",
                        head.join(" ")
                    );
                }
                for (offset, word) in progress.indirect_words.iter().enumerate() {
                    let physical = progress
                        .indirect_base
                        .unwrap_or_default()
                        .saturating_add((offset as u32).saturating_mul(4));
                    println!(
                        "probe-title: gpu indirect dword offset={} physical=0x{:08X} value=0x{:08X}",
                        offset, physical, word
                    );
                }
                println!(
                    "probe-title: gpu surface-less completed_draws={}",
                    progress.surface_less_draws
                );
                for (sequence, draw) in progress.surface_less_draw_history.iter().enumerate() {
                    println!(
                        "probe-title: M3 surface-less draw={} ring=0x{:08X} rptr={} initiator=0x{:08X} mode=0x{:08X} surface=0x{:08X} color=0x{:08X} pitch={}",
                        sequence,
                        draw.ring_physical_base,
                        draw.read_index,
                        draw.raw_initiator,
                        draw.mode,
                        draw.surface_info,
                        draw.color_info,
                        draw.surface_info & 0x3fff,
                    );
                }
                println!(
                    "probe-title: M3 surface-less summary count={} captured={} truncated={} stalled={:?}",
                    progress.surface_less_draws,
                    progress.surface_less_draw_history.len(),
                    progress.surface_less_draw_history_truncated,
                    progress.stalled,
                );
                if matches!(
                    progress.stalled,
                    Some(xenia_core::GpuCommandBlocker::UnsupportedPacket { .. })
                ) {
                    for delta in 0..6_u32 {
                        let at = (progress.read_index + delta) % (ring.size_bytes / 4);
                        let word = ring
                            .physical_base
                            .checked_add(at * 4)
                            .and_then(read_phys_word);
                        println!("probe-title: gpu blocked packet word={at} value={word:08X?}");
                    }
                    println!(
                        "probe-title: gpu coher_status_host=0x{:08X?}",
                        gpu.read_mmio_bytes(xenia_core::gpu::XENON_GPU_MMIO_BASE + 0x0A31 * 4, 4)
                    );
                }
                // M3.5/M3.6: evidence from the typed snapshot the live PM4
                // dispatcher built for the first INDIRECT_BUFFER triangle. The
                // draw may already have retired, so the pending draw is not the
                // source.
                if let Some(typed) = bridge_handle
                    .as_ref()
                    .and_then(|bridge| bridge.last_indirect_snapshot())
                {
                    let e = &typed.evidence;
                    println!(
                        "probe-title: M3.5.4 rt-evidence VALID draw_dword={} resolve_dword={} extent={}x{} scissor_tl=0x{:08X} scissor_br=0x{:08X}",
                        e.draw_packet_dword,
                        e.resolve_packet_dword,
                        e.width,
                        e.height,
                        e.scissor_tl,
                        e.scissor_br,
                    );
                    println!(
                        "probe-title: M3.5.4 edram base_tile={} pitch_tiles={} cols={} rows={} end_tile={} depth={:?}",
                        e.edram_base_tile,
                        e.edram_pitch_tiles,
                        e.edram_cols,
                        e.edram_rows,
                        e.edram_end_tile,
                        e.depth,
                    );
                    println!(
                        "probe-title: M3.5.4 resolve copy_command={} color_clear={} depth_clear={} dest_base=0x{:08X} dest_pitch_px={} dest_height_px={} layout={:?} footprint_end=0x{:08X} coherency={:08X?}",
                        e.copy_command,
                        e.color_clear,
                        e.depth_clear,
                        e.dest_base,
                        e.dest_pitch_pixels,
                        e.dest_height_pixels,
                        e.dest_layout,
                        e.dest_footprint_end,
                        e.coherency,
                    );
                    println!(
                        "probe-title: M3.5.4 regions dest={:08X?} indirect={:08X?}",
                        e.dest_region, e.indirect_region,
                    );
                    println!(
                        "probe-title: M3.5.5 resolve-rect={:?} vertices={:?} vertex_address=0x{:08X} covers_render_target={} copy_command={} color_clear={} depth_clear={}",
                        e.resolve_rect,
                        e.resolve_vertices,
                        e.resolve_vertex_address,
                        e.covers_render_target,
                        e.copy_command,
                        e.color_clear,
                        e.depth_clear,
                    );
                    println!(
                        "probe-title: M3.5.5 provenance draw_writers={} resolve_writers={}",
                        e.draw_register_writers.len(),
                        e.resolve_register_writers.len(),
                    );
                    for vertex in &e.vertex_buffers {
                        println!(
                            "probe-title: M3.5.4 vertex-buffer slot={} address=0x{:08X} bytes={} region={:08X?}",
                            vertex.slot, vertex.address, vertex.bytes, vertex.region,
                        );
                    }
                    let fields = typed.fields();
                    println!(
                        "probe-title: M3.5.5 snapshot fingerprint=0x{:016X} fields={} registers={} memory_words={} vs_dwords={} ps_dwords={}",
                        typed.fingerprint(),
                        fields.len(),
                        typed.registers.len(),
                        typed.memory.len(),
                        typed.vertex_microcode.len(),
                        typed.pixel_microcode.len(),
                    );
                    for field in &fields {
                        println!(
                            "probe-title: M3.5.5 field {} = {} <- {:?}",
                            field.name, field.value, field.source
                        );
                    }
                    println!(
                        "probe-title: M3.5.5 bridge-preflight {:?} raw={:?}",
                        xenia_vulkan::gpu_draw_bridge::preflight_guest_draw_snapshot(&typed),
                        typed.preflight().err(),
                    );
                    for divergence in xenia_vulkan::guest_draw_snapshot::CANARY_DIVERGENCES {
                        println!(
                            "probe-title: M3.5.5 canary-divergence {:?} field={:?} resolved_by={:?}",
                            divergence.class, divergence.field, divergence.resolved_by
                        );
                    }
                    let xex_sha256 = fs::read(path)
                        .map(|bytes| xenia_vulkan::guest_trace_gate::sha256_hex(&bytes))
                        .unwrap_or_default();
                    match xenia_vulkan::guest_trace_gate::verify_authentic_triangle_trace(
                        &xex_sha256,
                        Some(&typed),
                    ) {
                        Ok(report) => println!(
                            "probe-title: M3.5.6 gate PASS xex_sha256={xex_sha256} fingerprint=0x{:016X} fields={} rt={}x{} ib_derived_registers={}",
                            report.fingerprint,
                            report.fields,
                            report.render_target.0,
                            report.render_target.1,
                            report.ib_derived_registers,
                        ),
                        Err(error) => println!(
                            "probe-title: M3.5.6 gate FAIL xex_sha256={xex_sha256} {error:?}"
                        ),
                    }
                    // M3.6.1: the dispatcher built this very snapshot.
                    let dispatcher = bridge_handle
                        .as_ref()
                        .and_then(|bridge| bridge.last_indirect_snapshot_fingerprint());
                    println!(
                        "probe-title: M3.6.1 dispatcher snapshot fingerprint={} matches_probe_snapshot={}",
                        dispatcher.map_or("none".to_owned(), |f| format!("0x{f:016X}")),
                        dispatcher == Some(typed.fingerprint()),
                    );
                    // M3.6.2: translate and execute on a separate host device.
                    match typed.translate() {
                        Ok(translated) => {
                            println!(
                                "probe-title: M3.6.2 translated vs_fetches={} vs_interpolators={:?} ps_interpolators={:?} vs_spirv_words={} ps_spirv_words={} stream_bytes={}",
                                translated.vertex.fetches.len(),
                                translated.vertex.interpolators,
                                translated.pixel.interpolators,
                                translated.vertex.spirv.len(),
                                translated.pixel.spirv.len(),
                                translated.stream.len(),
                            );
                            match xenia_vulkan::guest_translated_draw::verify_translated_draw_on_device(
                                &translated,
                                &typed,
                            ) {
                                Ok(report) => println!(
                                    "probe-title: M3.6.2 shader-execution PASS device={:?} extent={} inside_samples={} outside_samples={} max_channel_error={}",
                                    report.device,
                                    report.extent,
                                    report.inside_samples,
                                    report.outside_samples,
                                    report.max_channel_error,
                                ),
                                Err(error) => println!(
                                    "probe-title: M3.6.2 shader-execution FAIL {error:?}"
                                ),
                            }
                        }
                        Err(failure) => {
                            println!("probe-title: M3.6.2 translation REJECTED {failure:?}")
                        }
                    }
                    // M3.6.3: the live dispatcher drew the triangle through EDRAM.
                    match bridge_handle
                        .as_ref()
                        .and_then(|bridge| bridge.last_edram_draw_report())
                    {
                        Some(report) => println!(
                            "probe-title: M3.6.4 raster physical_device={} scissor={:?} pipeline=depth_off,blend_pass_through,mask_rgba",
                            report.physical_device, report.scissor,
                        ),
                        None => println!("probe-title: M3.6.4 raster none"),
                    }
                    match bridge_handle
                        .as_ref()
                        .and_then(|bridge| bridge.last_edram_draw_report())
                    {
                        Some(report) => println!(
                            "probe-title: M3.6.3 edram-draw device={:?} extent={}x{} edram_base_tile={} edram_pitch_tiles={} loaded_from_guest_edram={} generation={} inside_checked={} outside_checked={} max_channel_error={}",
                            report.device,
                            report.extent.0,
                            report.extent.1,
                            report.edram_base_tile,
                            report.edram_pitch_tiles,
                            report.loaded_from_guest_edram,
                            report.generation,
                            report.inside_checked,
                            report.outside_checked,
                            report.max_channel_error,
                        ),
                        None => println!("probe-title: M3.6.3 edram-draw none"),
                    }
                    match bridge_handle
                        .as_ref()
                        .and_then(|bridge| bridge.last_resolve_report())
                    {
                        Some(report) => println!(
                            "probe-title: M3.6.5 resolve dest=0x{:08X} footprint_end=0x{:08X} pixels={} destination_hash=0x{:016X} clear_rgba={:?} depth_clear_unmodelled={} edram_generation={}",
                            report.destination_base,
                            report.footprint_end,
                            report.pixels,
                            report.destination_hash,
                            report.clear_rgba,
                            report.depth_clear_unmodelled,
                            report.edram_generation,
                        ),
                        None => println!("probe-title: M3.6.5 resolve none"),
                    }
                    // M3.6.9: hash of what is actually in guest memory after the
                    // run (the resolve footprint), read back through the guest's
                    // physical aperture, plus an optional viewable dump.
                    if let Some(report) = bridge_handle
                        .as_ref()
                        .and_then(|bridge| bridge.last_resolve_report())
                    {
                        let mut bytes = Vec::new();
                        let mut readable = true;
                        let mut address = report.destination_base;
                        while u64::from(address) < report.footprint_end {
                            match read_phys_word(address) {
                                Some(word) => bytes.extend_from_slice(&word.to_be_bytes()),
                                None => {
                                    readable = false;
                                    break;
                                }
                            }
                            address += 4;
                        }
                        if readable {
                            println!(
                                "probe-title: M3.6.9 framebuffer sha256={} bytes={} base=0x{:08X}",
                                xenia_vulkan::guest_trace_gate::sha256_hex(&bytes),
                                bytes.len(),
                                report.destination_base,
                            );
                            if let Ok(path) = std::env::var("XENIA_PROBE_FRAME_PPM") {
                                // Viewing aid only: untile with the production
                                // surface addressing; correctness is proven by tests.
                                // XENIA_PROBE_FRAME_SIZE=WxH overrides the 1280x720 default.
                                let (frame_width, frame_height) =
                                    std::env::var("XENIA_PROBE_FRAME_SIZE")
                                        .ok()
                                        .and_then(|value| {
                                            let (w, h) = value.split_once('x')?;
                                            Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
                                        })
                                        .unwrap_or((1280, 720));
                                let surface = xenia_vulkan::guest_color_target::GuestColorSurface {
                                    physical_base: report.destination_base,
                                    width: frame_width,
                                    height: frame_height,
                                    pitch_bytes: frame_width.next_multiple_of(32) * 4,
                                    layout: xenia_vulkan::guest_color_target::GuestColorLayout::TiledBgra8,
                                };
                                let mut ppm =
                                    format!("P6\n{frame_width} {frame_height}\n255\n").into_bytes();
                                for y in 0..frame_height {
                                    for x in 0..frame_width {
                                        let word =
                                            read_phys_word(surface.pixel_address(x, y) as u32)
                                                .unwrap_or(0);
                                        let [b, g, r, _a] = word.to_be_bytes();
                                        ppm.extend_from_slice(&[r, g, b]);
                                    }
                                }
                                let _ = fs::write(&path, ppm);
                            }
                        } else {
                            println!("probe-title: M3.6.9 framebuffer unreadable");
                        }
                    }
                    println!(
                        "probe-title: M3.6.3 edram generation={}",
                        bridge_handle
                            .as_ref()
                            .map_or(0, |bridge| bridge.edram_generation()),
                    );
                } else {
                    println!(
                        "probe-title: M3.5.4 rt-evidence unavailable: no INDIRECT_BUFFER triangle snapshot"
                    );
                }
                if let Some(state) = gpu.pending_draw_diagnostic() {
                    let snapshot = gpu.snapshot();
                    println!(
                        "probe-title: gpu first-draw ring-config={:?} writeback-config={:?}",
                        snapshot.ring, snapshot.writeback
                    );
                    let reg = |i: usize| state.registers.get(i).copied().unwrap_or(0);
                    println!(
                        "probe-title: gpu first-draw state raw=0x{:08X} mode=0x{:08X} surface=0x{:08X} color=0x{:08X} mask=0x{:08X} program=0x{:08X}",
                        state.draw.raw_initiator,
                        reg(0x2208),
                        reg(0x2000),
                        reg(0x2001),
                        reg(0x2104),
                        reg(0x2180),
                    );
                    for (stage, microcode) in [
                        ("vs", &state.vertex_microcode),
                        ("ps", &state.pixel_microcode),
                    ] {
                        println!(
                            "probe-title: gpu first-draw shader stage={stage} dwords={}",
                            microcode.len()
                        );
                        for (i, word) in microcode.iter().enumerate() {
                            println!(
                                "probe-title: gpu first-draw shader {stage}[{i}]=0x{word:08X}"
                            );
                        }
                    }
                    for (from, to) in [(0x2000, 0x2400), (0x4000, 0x5000)] {
                        for i in from..to {
                            let value = reg(i);
                            if value != 0 {
                                println!(
                                    "probe-title: gpu first-draw reg[0x{i:04X}]=0x{value:08X}"
                                );
                            }
                        }
                    }
                    // Vertex fetch constants: 32 groups of 6 dwords at 0x4800,
                    // each holding three 2-dword vertex slots. dword0 holds the
                    // type in bits 0..1 (3 = vertex) and the byte address in the
                    // upper bits; dword1 holds endianness (0..1) and the size in
                    // dwords (bits 2..25). Values come only from guest registers
                    // and guest memory; nothing here is synthesized.
                    for group in 0..32_usize {
                        for slot in 0..3_usize {
                            let base = 0x4800 + group * 6 + slot * 2;
                            let (d0, d1) = (reg(base), reg(base + 1));
                            if d0 & 3 != 3 {
                                continue;
                            }
                            let fetch_slot = group * 3 + slot;
                            let address = d0 & !3;
                            let size_dwords = (d1 >> 2) & 0x03FF_FFFF;
                            println!(
                                "probe-title: gpu first-draw vertex-fetch slot={fetch_slot} address=0x{address:08X} size_dwords={size_dwords} endian={} raw=[0x{d0:08X},0x{d1:08X}]",
                                d1 & 3,
                            );
                            for i in 0..size_dwords.min(64) {
                                let word = address.checked_add(i * 4).and_then(read_phys_word);
                                println!(
                                    "probe-title: gpu first-draw vertex-fetch slot={fetch_slot} word[{i}]={word:08X?}"
                                );
                            }
                        }
                    }
                    let start = progress.read_index.saturating_sub(8);
                    let end = progress
                        .read_index
                        .saturating_add(8)
                        .min(ring.size_bytes / 4);
                    for i in start..end {
                        let word = ring
                            .physical_base
                            .checked_add(i * 4)
                            .and_then(read_phys_word);
                        println!("probe-title: gpu first-draw ring[{i}]={word:08X?}");
                    }
                }
                if let Some(draw) = progress.pending_draw {
                    println!(
                        "probe-title: gpu pending draw type={} index_count={} index_size_bytes={} source={:?} major_mode_explicit={} viz_token={:?}",
                        draw.primitive_type,
                        draw.index_count,
                        draw.index_size_bytes,
                        draw.index_source,
                        draw.major_mode_explicit,
                        draw.viz_query_condition,
                    );
                    println!(
                        "probe-title: gpu first draw triangle_shape_gate={} (RT/VS/PS/coverage/readback not proven)",
                        guest_triangle_shape_gate(&draw),
                    );
                }
                if let Some(write_index) = write_pointer {
                    let dwords = ring.size_bytes / 4;
                    if dwords != 0 && write_index < dwords {
                        if let Some(base) = ring.physical_base.checked_add(0xA000_0000) {
                            let size = write_index as usize * 4;
                            match runtime.processes.read_guest_bytes(
                                boot.process_id,
                                GuestAddress(base),
                                size,
                            ) {
                                Ok(bytes) => {
                                    let words = bytes
                                        .chunks_exact(4)
                                        .map(|part| {
                                            u32::from_be_bytes(
                                                part.try_into().expect("four-byte word"),
                                            )
                                        })
                                        .collect::<Vec<_>>();
                                    match decode_pm4_packets(&words) {
                                        Ok(packets) => {
                                            println!(
                                                "probe-title: gpu pm4 decoded_packets={} submitted_dwords={}",
                                                packets.len(),
                                                write_index,
                                            );
                                            for packet in packets.iter().take(48) {
                                                println!(
                                                    "probe-title: gpu pm4 offset={} header=0x{:08X} payload={} kind={:?}",
                                                    packet.offset_dwords,
                                                    packet.header,
                                                    packet.payload_dwords,
                                                    packet.kind,
                                                );
                                            }
                                        }
                                        Err(error) => {
                                            println!(
                                                "probe-title: gpu pm4 decode blocked={error:?} submitted_dwords={write_index}",
                                            );
                                        }
                                    }
                                }
                                Err(error) => {
                                    println!("probe-title: gpu pm4 ring unreadable={error:?}");
                                }
                            }
                        }
                        // Record the beginning and the tail of the actual
                        // submitted ring without modifying guest memory.
                        for index in 0..dwords.min(64) {
                            let word = ring
                                .physical_base
                                .checked_add(index * 4)
                                .and_then(read_phys_word);
                            println!("probe-title: gpu ring word={index} value={word:08X?}");
                        }
                        let start = write_index.saturating_sub(128);
                        for index in start..write_index {
                            if index < 32 {
                                continue;
                            }
                            let word = ring
                                .physical_base
                                .checked_add(index * 4)
                                .and_then(read_phys_word);
                            println!("probe-title: gpu ring tail word={index} value={word:08X?}");
                        }
                        if let (Some(indirect_base), Some(indirect_dwords)) =
                            (progress.indirect_base, progress.indirect_dwords)
                        {
                            for offset in 0..indirect_dwords.min(512) {
                                let physical = indirect_base.checked_add(offset * 4);
                                let word = physical.and_then(read_phys_word);
                                println!(
                                    "probe-title: gpu indirect raw word={offset} physical={physical:08X?} value={word:08X?}"
                                );
                            }
                        }
                    }
                }
            }
            println!("probe-title: total virtual allocation calls={allocation_calls}");
            let guest_physical_writes = runtime.guest_gpu_state().guest_physical_cpu_write_trace();
            println!(
                "probe-title: guest physical CPU writes total={} bytes={} samples={}",
                guest_physical_writes.writes,
                guest_physical_writes.bytes,
                guest_physical_writes.samples.len(),
            );
            for sample in &guest_physical_writes.samples {
                println!(
                    "probe-title: guest physical CPU write sequence={} pc=0x{:08X} physical=0x{:08X} bytes={} fnv1a64=0x{:016X}",
                    sample.sequence,
                    sample.instruction_pc,
                    sample.physical_address,
                    sample.byte_length,
                    sample.fnv1a64,
                );
            }
            let final_gpu_progress = runtime.guest_gpu_state().command_progress();
            println!(
                "probe-title: gpu presentation accepted={} failures={} observed={} last_error={:?}",
                final_gpu_progress.presented_swap_requests_total,
                final_gpu_progress.swap_presentation_failures_total,
                final_gpu_progress.observed_swap_requests_total,
                final_gpu_progress.last_swap_presentation_error,
            );
            if let Some(request) = final_gpu_progress.last_presented_swap_request {
                println!(
                    "probe-title: gpu last presented guest frame ring=0x{:08X} rptr={} frontbuffer=0x{:08X} extent={}x{}",
                    request.ring_physical_base,
                    request.read_index,
                    request.frontbuffer_physical_address,
                    request.width,
                    request.height,
                );
            }
            println!(
                "probe-title: gpu scanout presentation requests={} accepted={} failures={} last_error={:?}",
                final_gpu_progress.scanout_flip_requests_total,
                final_gpu_progress.presented_scanout_frames_total,
                final_gpu_progress.scanout_presentation_failures_total,
                final_gpu_progress.last_scanout_presentation_error,
            );
            if let Some(request) = final_gpu_progress.last_presented_scanout_request {
                println!(
                    "probe-title: gpu last presented scanout frame base=0x{:08X} pitch_pixels={} extent={}x{}",
                    request.physical_base, request.pitch_pixels, request.width, request.height,
                );
            }
            for (lock, holder) in runtime.held_spin_locks() {
                println!("probe-title: spin lock 0x{lock:08X} held by thread {holder}");
            }
            for thread_id in boot.main_thread_id..boot.main_thread_id + 64 {
                if let Some(thread) = runtime.scheduler.thread(thread_id) {
                    println!(
                        "probe-title: guest thread id={} state={:?} pc=0x{:08X} priority={} affinity=0x{:X} cpu={} entry=0x{:08X} r3=0x{:08X} r4=0x{:08X} lr=0x{:08X}",
                        thread.id,
                        thread.state,
                        thread.context.pc,
                        thread.priority,
                        thread.affinity_mask,
                        thread.active_cpu,
                        thread.start_address,
                        thread.context.gpr[3] as u32,
                        thread.context.gpr[4] as u32,
                        thread.context.lr as u32,
                    );
                    // Xbox 360 ABI back chain: *(sp) is the caller's sp and the caller's return
                    // address sits at (caller sp - 8).
                    let mut sp = thread.context.gpr[1] as u32;
                    let mut chain = Vec::new();
                    for _ in 0..10 {
                        let read_word = |address: u32| {
                            runtime
                                .processes
                                .read_guest_bytes(boot.process_id, GuestAddress(address), 4)
                                .ok()
                                .map(|bytes| u32::from_be_bytes(bytes[..4].try_into().unwrap()))
                        };
                        let Some(back) = read_word(sp) else { break };
                        if back <= sp || back == 0 {
                            break;
                        }
                        let Some(ret) = read_word(back.wrapping_sub(8)) else {
                            break;
                        };
                        chain.push(format!("0x{ret:08X}"));
                        sp = back;
                    }
                    println!("probe-title:   return chain {}", chain.join(" <- "));
                    println!(
                        "probe-title:   srr0=0x{:08X} srr1=0x{:08X} dar=0x{:08X} dsisr=0x{:08X} ctr=0x{:08X}",
                        thread.context.srr0,
                        thread.context.srr1,
                        thread.context.dar,
                        thread.context.dsisr,
                        thread.context.ctr
                    );
                }
            }
            {
                let (submitted, dropped) = runtime.audio_frame_counts();
                if submitted + dropped > 0 {
                    let fingerprint = runtime.audio_fingerprint();
                    println!(
                        "probe-title: audio submitted_frames={submitted} dropped_frames={dropped} samples={} nonzero_samples={} peak={} fnv1a64=0x{:016X}",
                        fingerprint.samples,
                        fingerprint.nonzero_samples,
                        fingerprint.peak(),
                        fingerprint.fnv1a64
                    );
                }
            }
            if std::env::var_os("XENIA_PROBE_SYSCALL_COUNTS").is_some() {
                let mut syscall_counts = BTreeMap::<(String, u16), u64>::new();
                for (index, calls) in import_calls.values().filter(|(_, calls)| *calls > 0) {
                    let import = &boot.imports[*index];
                    *syscall_counts
                        .entry((import.library_name.clone(), import.ordinal))
                        .or_default() += calls;
                }
                let mut counts: Vec<_> = syscall_counts.iter().collect();
                counts.sort_by_key(|(_, count)| std::cmp::Reverse(**count));
                for ((library, ordinal), count) in counts.iter().take(25) {
                    println!(
                        "probe-title: syscall count {library} ordinal=0x{ordinal:04X} calls={count}"
                    );
                }
            }
            println!(
                "probe-title: last interpreter srr0=0x{:08X} srr1=0x{:08X} lr=0x{:08X} ctr=0x{:08X} dar=0x{:08X} dsisr=0x{:08X}",
                interpreter.state.srr0,
                interpreter.state.srr1,
                interpreter.state.lr,
                interpreter.state.ctr,
                interpreter.state.dar,
                interpreter.state.dsisr
            );
            {
                let ring = xenia_core::kernel::dump_pc_ring();
                if !ring.is_empty() {
                    let text: Vec<String> = ring.iter().map(|pc| format!("{pc:08X}")).collect();
                    println!(
                        "probe-title: pc ring at stop (oldest first): {}",
                        text.join(" ")
                    );
                }
            }
            if let Ok(spec) = std::env::var("XENIA_PROBE_PEEK") {
                // Analysis aid: `ADDR:WORDS,ADDR:WORDS` (hex) prints guest words at the stop.
                for item in spec.split(',') {
                    let mut parts = item.split(':');
                    let address = parts.next().and_then(|text| {
                        u32::from_str_radix(text.trim_start_matches("0x"), 16).ok()
                    });
                    let words = parts.next().and_then(|text| text.parse::<u32>().ok());
                    if let (Some(address), Some(words)) = (address, words) {
                        let mut line = format!("probe-title: peek 0x{address:08X}:");
                        for index in 0..words {
                            match runtime.processes.read_guest_bytes(
                                boot.process_id,
                                GuestAddress(address + index * 4),
                                4,
                            ) {
                                Ok(bytes) => line.push_str(&format!(
                                    " {:08X}",
                                    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
                                )),
                                Err(_) => line.push_str(" ????????"),
                            }
                        }
                        println!("{line}");
                    }
                }
            }
            println!(
                "probe-title: bounded continuation; instructions={}, pc=0x{:08X}, sp=0x{:016X}, lowest_sp=0x{:016X}, reason={}",
                quanta_completed,
                interpreter.state.pc,
                interpreter.state.gpr[1],
                lowest_stack_pointer,
                stop_reason
            );
            if diagnostic_gpu_present {
                println!("probe-title: keeping Linux presentation window open for 5 seconds");
                std::thread::sleep(Duration::from_secs(5));
            }
            println!("probe-title: diagnostic only; title boot was not demonstrated");
            Ok(())
        }
        Some("trace-xex") => {
            let path = args.next().ok_or_else(|| {
                io::Error::new(ErrorKind::InvalidInput, "missing diagnostic XEX path")
            })?;
            if args.next().is_some() {
                return Err(
                    io::Error::new(ErrorKind::InvalidInput, "unexpected extra arguments").into(),
                );
            }
            let bytes = fs::read(&path)?;
            let header = parse_xex2_header(&bytes)?;
            if header.module_flags & 0x0000_0001 == 0 {
                return Err(io::Error::new(
                    ErrorKind::InvalidInput,
                    "diagnostic XEX is not a title",
                )
                .into());
            }
            let revision = env::var("XENIA_RUST_REVISION")
                .ok()
                .filter(|sha| sha.len() == 40 && sha.chars().all(|c| c.is_ascii_hexdigit()))
                .unwrap_or_else(|| "unknown".to_owned());
            let runtime =
                KernelRuntime::new().map_err(|error| io::Error::other(format!("{error:?}")))?;
            let boot = runtime
                .load_xex_process_from_bytes(0xCAFE, &bytes)
                .map_err(|error| io::Error::other(format!("{error:?}")))?;
            let process = runtime
                .processes
                .process(boot.process_id)
                .ok_or_else(|| io::Error::other("missing guest process after bootstrap"))?;
            let mut interpreter = PpcInterpreter::default();
            let result = runtime
                .run_guest_quantum(0, &mut interpreter, 2, |_, _| Err(STATUS_NOT_SUPPORTED))
                .map_err(|error| io::Error::other(format!("{error:?}")))?
                .ok_or_else(|| io::Error::other("guest thread was not scheduled"))?;
            if result.0 != boot.main_thread_id || result.1 != 2 {
                return Err(io::Error::other("unexpected guest quantum result").into());
            }
            // Stable diagnostic trace, not a claim of commercial-title boot.
            // This initial runner covers the synthetic fixture with exactly
            // two PPC instructions and no imported guest callbacks.
            println!(
                concat!(
                    "{{\"schema\":\"xenia.kernel.trace.v1\",",
                    "\"fixture\":\"synthetic-ppc-li42-nop-return-v1\",",
                    "\"revision\":\"{}\",",
                    "\"events\":[",
                    "{{\"domain\":\"loader\",\"event\":\"load_xex\",",
                    "\"state\":{{\"entry_point\":{},\"imports\":{}}}}},",
                    "{{\"domain\":\"cpu\",\"event\":\"quantum\",",
                    "\"state\":{{\"thread\":{},\"executed\":{},",
                    "\"pc\":{},\"gpr3\":{}}}}}",
                    "]}}"
                ),
                revision,
                process.entry_point,
                boot.imports.len(),
                boot.main_thread_id,
                result.1,
                interpreter.state.pc,
                interpreter.state.gpr[3]
            );
            Ok(())
        }
        Some("--version") | Some("-V") => {
            println!("xenia-rust {}", env!("CARGO_PKG_VERSION"));
            println!("experimental Rust rewrite; game execution is not implemented");
            Ok(())
        }
        Some("--help") | Some("-h") | None => {
            println!("Xenia Rust rewrite — experimental diagnostic tools");
            println!();
            println!("Usage:");
            println!("  xenia-rust probe-vulkan");
            println!("  xenia-rust inspect-xex <file.xex>");
            println!("  xenia-rust inspect-pe <decompressed-image.bin>");
            println!("  xenia-rust trace-xex <synthetic-diagnostic.xex>");
            println!("  xenia-rust probe-title <homebrew-title.xex>");
            println!("  xenia-rust --version");
            println!("  xenia-rust --help");
            println!();
            println!(
                "The current build can inspect XEX2 and Xbox PE32 metadata; it cannot run games."
            );
            Ok(())
        }
        Some(command) => Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("unknown command '{command}'; use --help"),
        )
        .into()),
    }
}

/// Analysis aid: the title's heaps and stacks (guest addresses below 0x40000000) as a sparse
/// file, where the offset is the address.
fn dump_low_memory(
    path: &std::path::Path,
    memory: &xenia_core::guest_arena::FlatMemory,
) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    let file = fs::File::create(path)?;
    let mut page = [0_u8; 0x1000];
    for address in (0..0x4000_0000_u32).step_by(page.len()) {
        if memory.copy_out(address, &mut page) == page.len() && page.iter().any(|byte| *byte != 0) {
            file.write_all_at(&page, u64::from(address))?;
        }
    }
    Ok(())
}

/// Copies the regular files below `root` into the guest VFS under `game:\`.
/// The guest only ever sees the copies; symlinks are not followed and nothing
/// is written back to the host.
fn mount_game_directory(
    runtime: &KernelRuntime,
    root: &std::path::Path,
) -> Result<usize, Box<dyn std::error::Error>> {
    fn walk(
        runtime: &KernelRuntime,
        directory: &std::path::Path,
        guest_prefix: &str,
        count: &mut usize,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut entries: Vec<_> = std::fs::read_dir(directory)?.collect::<Result<_, _>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let kind = entry.file_type()?;
            let guest_path = format!("{guest_prefix}{name}");
            if kind.is_dir() {
                walk(runtime, &entry.path(), &format!("{guest_path}\\"), count)?;
            } else if kind.is_file() {
                runtime
                    .mount_guest_virtual_file(&guest_path, std::fs::read(entry.path())?)
                    .map_err(|status| {
                        io::Error::new(
                            ErrorKind::InvalidInput,
                            format!("cannot mount {guest_path}: status 0x{status:08X}"),
                        )
                    })?;
                *count += 1;
            }
        }
        Ok(())
    }
    let mut count = 0;
    walk(runtime, root, "game:\\", &mut count)?;
    Ok(count)
}

#[cfg(test)]
mod guest_draw_probe_tests {
    use super::*;
    use xenia_core::gpu::decode_gpu_draw_packet;

    #[test]
    fn authentic_one_point_autoindex_does_not_pass_triangle_gate() {
        // Public XSDK homebrew first DRAW_INDX_2 initiator (PM4 offset 769).
        let point = decode_gpu_draw_packet(0x36, &[0x0001_0081]).unwrap();
        assert_eq!(point.primitive_type, 1);
        assert_eq!(point.index_count, 1);
        assert_eq!(guest_triangle_shape_gate(&point), "unsupported-primitive");
        let triangle = decode_gpu_draw_packet(0x36, &[0x0003_0084]).unwrap();
        assert_eq!(guest_triangle_shape_gate(&triangle), "shape-eligible-only");
        let short_triangle = decode_gpu_draw_packet(0x36, &[0x0002_0084]).unwrap();
        assert_eq!(
            guest_triangle_shape_gate(&short_triangle),
            "unsupported-index-count"
        );
    }
}
