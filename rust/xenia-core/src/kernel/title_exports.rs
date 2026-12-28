//! Exports retail titles call once they are past their title screen: profile settings,
//! enumerators, system dialogs, timers and mutants by handle, and time conversions.
//! Results follow Canary's `xam_user.cc`, `xam_ui.cc`, `xam_enum.cc` and `xboxkrnl_*.cc`.

use super::*;
use std::collections::VecDeque;

pub(super) type NotifyQueues = Arc<Mutex<HashMap<Handle, VecDeque<(u32, u32)>>>>;
/// Values a title stored in the profile, by setting id.
pub(super) type ProfileSettings = Arc<Mutex<HashMap<u32, Vec<u8>>>>;
pub(super) type Enumerators = Arc<Mutex<HashMap<u32, Enumerator>>>;

/// Items a XAM enumerator still has to hand out, and its answer once there are none.
pub(super) struct Enumerator {
    pub items: VecDeque<Vec<u8>>,
    pub exhausted: u32,
    /// Guest address of the structure behind it, for the ones a title's own library fills.
    pub structure: u32,
}

impl Enumerator {
    pub(super) fn new(items: VecDeque<Vec<u8>>) -> Self {
        Self {
            items,
            exhausted: ERROR_NO_MORE_FILES as u32,
            structure: 0,
        }
    }
}

pub(super) const GAMER_TILE_WRITE_TIME: Duration = Duration::from_millis(50);
const ERROR_NO_SUCH_USER: u64 = 0x525;
const ERROR_INVALID_PARAMETER: u64 = 0x57;
const ERROR_INSUFFICIENT_BUFFER: u64 = 0x7A;
const ERROR_CANCELLED: u32 = 0x4C7;
const SETTING_SIZE: u32 = 40;
const STATUS_MUTANT_NOT_OWNED: u64 = 0xC000_0046;
const STATUS_OBJECT_TYPE_MISMATCH: u64 = 0xC000_0024;

/// Queues a system notification with every listener and signals it.
pub(super) fn broadcast(queues: &NotifyQueues, objects: &ObjectTable, id: u32, parameter: u32) {
    if let Ok(mut queues) = queues.lock() {
        for (handle, queue) in queues.iter_mut() {
            queue.push_back((id, parameter));
            let _ = objects.set_event(*handle);
        }
    }
}

/// Tells the title that a screen of the console came up or went away.
pub(super) fn broadcast_system_ui(queues: &NotifyQueues, objects: &ObjectTable, shown: bool) {
    broadcast(queues, objects, 0x0000_0009, shown.into());
}

/// Bytes of variable data a profile setting id declares (wide strings and binary only).
fn extra_bytes(id: u32) -> u32 {
    if matches!(id >> 28, 4 | 6) {
        id >> 16 & 0xFFF
    } else {
        0
    }
}

/// Reads and writes of guest memory for one call; failures become `STATUS_INVALID_PARAMETER`.
#[derive(Clone)]
pub(super) struct Guest(pub(super) ProcessTable);

impl Guest {
    pub(super) fn read(
        &self,
        process: u32,
        address: u32,
        length: usize,
    ) -> Result<Vec<u8>, NtStatus> {
        self.0
            .read_guest_bytes(process, GuestAddress(address), length)
            .map_err(|_| STATUS_INVALID_PARAMETER)
    }

    pub(super) fn word(&self, process: u32, address: u32) -> Result<u32, NtStatus> {
        self.read(process, address, 4)
            .map(|bytes| u32::from_be_bytes(bytes.try_into().expect("four bytes")))
    }

    pub(super) fn write(&self, process: u32, address: u32, bytes: &[u8]) -> Result<(), NtStatus> {
        self.0
            .write_guest_bytes(process, GuestAddress(address), bytes)
            .map_err(|_| STATUS_INVALID_PARAMETER)
    }

    /// Writes an optional 32-bit output.
    pub(super) fn put(&self, process: u32, address: u32, value: u32) -> Result<(), NtStatus> {
        if address == 0 {
            return Ok(());
        }
        self.write(process, address, &value.to_be_bytes())
    }
}

pub(super) fn word_argument(arguments: &[u64], index: usize) -> u32 {
    arguments.get(index).copied().unwrap_or(0) as u32
}

/// Days since 1601-01-01 to (year, month, day), and back.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 584_694;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    (year_of_era + era * 400 + i64::from(month <= 2), month, day)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let shifted = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 584_694
}

/// `TIME_FIELDS`: year, month, day, hour, minute, second, milliseconds, weekday.
fn time_fields(time: i64) -> [u16; 8] {
    let milliseconds = time.div_euclid(10_000);
    let days = milliseconds.div_euclid(86_400_000);
    let rest = milliseconds.rem_euclid(86_400_000);
    let (year, month, day) = civil_from_days(days);
    [
        year,
        month,
        day,
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000,
        (days + 1).rem_euclid(7),
    ]
    .map(|field| field as u16)
}

fn time_from_fields(fields: [u16; 7]) -> Option<i64> {
    let [year, month, day, hour, minute, second, millisecond] = fields.map(i64::from);
    let valid = (1601..=30_827).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60
        && millisecond < 1000;
    let days = days_from_civil(year, month, day);
    // The 31st of a shorter month does not survive the round trip.
    if !valid || civil_from_days(days) != (year, month, day) {
        return None;
    }
    let seconds = ((days * 24 + hour) * 60 + minute) * 60 + second;
    Some((seconds * 1000 + millisecond) * 10_000)
}

fn compare_strings(first: &[u8], second: &[u8], ignore_case: bool) -> i32 {
    let fold = |byte: &u8| {
        i32::from(if ignore_case {
            byte.to_ascii_uppercase()
        } else {
            *byte
        })
    };
    first
        .iter()
        .zip(second)
        .map(|(a, b)| fold(a) - fold(b))
        .find(|difference| *difference != 0)
        .unwrap_or(first.len() as i32 - second.len() as i32)
}

impl KernelRuntime {
    pub(super) fn bind_title_export(
        &self,
        library: &str,
        name: &str,
        call: impl Fn(KernelCallContext, &[u64]) -> Result<u64, NtStatus> + Send + Sync + 'static,
    ) -> Result<(), KernelError> {
        self.exports.bind_contextual_export(
            &self.modules,
            library,
            &KernelImportSymbol::Name(name.to_owned()),
            Arc::new(call),
        )?;
        Ok(())
    }

    pub(super) fn register_title_exports(&self) -> Result<(), KernelError> {
        self.register_profile_settings()?;
        self.register_enumerators()?;
        self.register_dialogs()?;
        self.register_xam_services()?;
        self.register_handle_objects()?;
        self.register_tasks_and_waits()?;
        self.register_string_helpers()?;
        self.register_signal_and_wait()?;
        self.register_xam_apps()?;
        self.register_sockets()?;
        self.register_hashes()?;
        self.register_ciphers()?;
        self.register_kernel_stacks()?;
        self.register_time_conversions()
    }

    fn register_profile_settings(&self) -> Result<(), KernelError> {
        const XAM: &str = "xam.xex";
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let (profile, settings) = (self.user_profile.clone(), self.profile_settings.clone());
        // (title, user, xuid_count, xuids*, setting_count, ids*, buffer_size*, buffer*,
        // overlapped*)
        self.bind_title_export(XAM, "XamUserReadProfileSettings", move |context, args| {
            const HEADER_SIZE: u32 = 8;
            let pid = context.process_id;
            let argument = |index| word_argument(args, index);
            let (user, xuid_count, xuids, count) =
                (argument(1), argument(2), argument(3), argument(4));
            let (ids, size_pointer, buffer, overlapped) =
                (argument(5), argument(6), argument(7), argument(8));
            if !(1..=32).contains(&count) || size_pointer == 0 {
                return Ok(ERROR_INVALID_PARAMETER);
            }
            let buffer_size = guest.word(pid, size_pointer)?;
            if buffer_size != 0 && buffer == 0 {
                return Ok(ERROR_INVALID_PARAMETER);
            }
            let ids: Vec<u32> = guest
                .read(pid, ids, count as usize * 4)?
                .chunks_exact(4)
                .map(|word| u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
                .collect();
            let extra: u32 = ids.iter().map(|id| extra_bytes(*id)).sum();
            let users = if xuids != 0 { xuid_count } else { 1 };
            let needed = (count * SETTING_SIZE + extra)
                .saturating_mul(users)
                .saturating_add(HEADER_SIZE);
            if buffer == 0 || buffer_size < needed {
                if buffer_size == 0 {
                    guest.put(pid, size_pointer, needed)?;
                }
                return Ok(ERROR_INSUFFICIENT_BUFFER);
            }
            let finish = |result: u32, extended: u32| {
                if overlapped == 0 {
                    return Ok(u64::from(result));
                }
                complete_xam_overlapped(&guest.0, &objects, pid, overlapped, result, 0, extended)?;
                Ok(ERROR_IO_PENDING)
            };
            let signed_in = profile
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .is_some();
            if !signed_in || (xuids == 0 && user != 0) {
                return finish(ERROR_FUNCTION_FAILED, X_E_NO_SUCH_USER as u32);
            }
            let settings = settings.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            let mut block = vec![0_u8; (HEADER_SIZE + count * SETTING_SIZE + extra) as usize];
            let mut put = |at: u32, value: u32| {
                block[at as usize..at as usize + 4].copy_from_slice(&value.to_be_bytes());
            };
            put(0, count);
            put(4, buffer + HEADER_SIZE);
            let mut data = HEADER_SIZE + count * SETTING_SIZE;
            let mut copies = Vec::new();
            for (index, id) in ids.iter().enumerate() {
                let at = HEADER_SIZE + index as u32 * SETTING_SIZE;
                let stored = settings.get(id);
                // Source: 1 = console default, 2 = written by the title.
                put(at, if stored.is_some() { 2 } else { 1 });
                put(at + 8, user);
                put(at + 16, *id);
                put(at + 24, (id >> 28) << 24);
                if let Some(value) = stored {
                    if matches!(id >> 28, 4 | 6) {
                        put(at + 32, value.len() as u32);
                        put(at + 36, buffer + data);
                        copies.push((data as usize, value.clone()));
                    } else {
                        copies.push((at as usize + 32, value.clone()));
                    }
                }
                data += extra_bytes(*id);
            }
            for (at, value) in copies {
                block[at..at + value.len()].copy_from_slice(&value);
            }
            guest.write(pid, buffer, &block)?;
            finish(0, 0)
        })?;

        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let (profile, settings) = (self.user_profile.clone(), self.profile_settings.clone());
        let queues = self.notify_queues.clone();
        // (title, user, setting_count, settings*, overlapped*)
        self.bind_title_export(XAM, "XamUserWriteProfileSettings", move |context, args| {
            let pid = context.process_id;
            let argument = |index| word_argument(args, index);
            let (user, count, source, overlapped) =
                (argument(1), argument(2), argument(3), argument(4));
            if !(1..=32).contains(&count) || source == 0 {
                return Ok(ERROR_INVALID_PARAMETER);
            }
            let signed_in = profile
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .is_some();
            let mut result = (0, 0);
            if user == 0 && signed_in {
                let block = guest.read(pid, source, (count * SETTING_SIZE) as usize)?;
                let mut settings = settings.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
                for setting in block.chunks_exact(SETTING_SIZE as usize) {
                    let word = |at: usize| {
                        u32::from_be_bytes(setting[at..at + 4].try_into().expect("four bytes"))
                    };
                    let id = word(16);
                    let value = if matches!(id >> 28, 4 | 6) {
                        let length = word(32).min(extra_bytes(id));
                        if length == 0 || word(36) == 0 {
                            Vec::new()
                        } else {
                            guest.read(pid, word(36), length as usize)?
                        }
                    } else {
                        setting[32..40].to_vec()
                    };
                    settings.insert(id, value);
                }
                drop(settings);
                broadcast(&queues, &objects, 0x0000_000E, 1);
            } else {
                result = (ERROR_NO_SUCH_USER as u32, 0x8007_0525);
            }
            if overlapped == 0 {
                return Ok(u64::from(result.0));
            }
            complete_xam_overlapped(&guest.0, &objects, pid, overlapped, result.0, 0, result.1)?;
            Ok(ERROR_IO_PENDING)
        })
    }

    fn register_enumerators(&self) -> Result<(), KernelError> {
        const XAM: &str = "xam.xex";
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let lists = self.content_enumerators.clone();
        // (handle, flags, buffer*, buffer_size, items*, overlapped*)
        self.bind_title_export(XAM, "XamEnumerate", move |context, args| {
            let pid = context.process_id;
            let argument = |index| word_argument(args, index);
            let (buffer, capacity) = (argument(2), argument(3) as usize);
            let (items_pointer, overlapped) = (argument(4), argument(5));
            let mut lists = lists.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
            let Some(enumerator) = lists.get_mut(&argument(0)) else {
                return Ok(6); // ERROR_INVALID_HANDLE
            };
            let pending = &mut enumerator.items;
            let size = pending.front().map_or(1, Vec::len);
            let take = (capacity / size).min(pending.len());
            let result = if buffer == 0 {
                ERROR_INVALID_PARAMETER as u32
            } else if pending.is_empty() {
                enumerator.exhausted
            } else if take == 0 {
                ERROR_INSUFFICIENT_BUFFER as u32
            } else {
                let bytes: Vec<u8> = pending.drain(..take).flatten().collect();
                guest.write(pid, buffer, &bytes)?;
                0
            };
            drop(lists);
            let items = if result == 0 { take as u32 } else { 0 };
            if overlapped == 0 {
                guest.put(pid, items_pointer, items)?;
                return Ok(u64::from(result));
            }
            let (outcome, extended) = if result == 0 {
                (0, 0)
            } else {
                (ERROR_FUNCTION_FAILED, 0x8007_0000 | result)
            };
            complete_xam_overlapped(
                &guest.0, &objects, pid, overlapped, outcome, items, extended,
            )?;
            Ok(ERROR_IO_PENDING)
        })?;

        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let lists = self.content_enumerators.clone();
        // (user, app, open_message, close_message, extra_size, items_per_call, flags, handle*):
        // the services these list from (friends, sessions, playlists) are all empty here.
        self.bind_title_export(XAM, "XamCreateEnumeratorHandle", move |context, args| {
            const HEADER: u32 = 0x18;
            const MAX_EXTRA: u32 = 0x10_0000;
            let argument = |index| word_argument(args, index);
            let (extra, output) = (argument(4), argument(7));
            if output == 0 || extra > MAX_EXTRA {
                return Ok(ERROR_INVALID_PARAMETER);
            }
            let structure = guest
                .0
                .allocate_shared_kernel_memory(
                    (HEADER + extra) as usize,
                    16,
                    MemoryPermissions::READ_WRITE,
                )
                .map_err(kernel_error_status)?
                .0;
            let mut bytes = Vec::new();
            for word in [1, 2, 3, 0, 5, 6].map(argument) {
                bytes.extend_from_slice(&word.to_be_bytes());
            }
            guest.write(context.process_id, structure, &bytes)?;
            let handle = objects
                .create_event(true, false, None)
                .map_err(kernel_error_status)?;
            let mut enumerator = Enumerator::new(VecDeque::new());
            enumerator.structure = structure;
            lists
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .insert(handle, enumerator);
            guest.put(context.process_id, output, handle)?;
            Ok(0)
        })?;
        let guest = Guest(self.processes.clone());
        let lists = self.content_enumerators.clone();
        // (handle, structure*)
        self.bind_title_export(
            XAM,
            "XamGetPrivateEnumStructureFromHandle",
            move |context, args| {
                let structure = lists
                    .lock()
                    .map_err(|_| STATUS_INVALID_PARAMETER)?
                    .get(&word_argument(args, 0))
                    .map_or(0, |enumerator| enumerator.structure);
                if structure == 0 {
                    return Ok(STATUS_INVALID_HANDLE as u32 as u64);
                }
                guest.put(context.process_id, word_argument(args, 1), structure)?;
                Ok(0)
            },
        )?;

        // Achievements and leaderboards: valid enumerators with nothing in them.
        let empty = |guest: Guest, objects: ObjectTable, lists: Enumerators| {
            move |pid: u32, handle_pointer: u32| -> Result<u64, NtStatus> {
                let handle = objects
                    .create_event(true, false, None)
                    .map_err(kernel_error_status)?;
                lists
                    .lock()
                    .map_err(|_| STATUS_INVALID_PARAMETER)?
                    .insert(handle, Enumerator::new(VecDeque::new()));
                guest.put(pid, handle_pointer, handle)?;
                Ok(0)
            }
        };
        let guest = Guest(self.processes.clone());
        let create = empty(
            guest.clone(),
            self.objects.clone(),
            self.content_enumerators.clone(),
        );
        // (title, user, xuid, flags, offset, count, buffer_size*, handle*)
        self.bind_title_export(
            XAM,
            "XamUserCreateAchievementEnumerator",
            move |context, args| {
                let argument = |index| word_argument(args, index);
                let (user, count) = (argument(1), argument(5));
                let (size_pointer, handle_pointer) = (argument(6), argument(7));
                if count == 0 || user >= 4 || size_pointer == 0 || handle_pointer == 0 {
                    return Ok(ERROR_INVALID_PARAMETER);
                }
                let entry = 36 + if argument(3) & 7 != 0 { 464 } else { 0 };
                guest.put(context.process_id, size_pointer, entry * count)?;
                create(context.process_id, handle_pointer)
            },
        )?;
        let guest = Guest(self.processes.clone());
        let create = empty(
            guest.clone(),
            self.objects.clone(),
            self.content_enumerators.clone(),
        );
        // (title, user, count, flags, size, stats*, buffer_size*, handle*)
        self.bind_title_export(XAM, "XamUserCreateStatsEnumerator", move |context, args| {
            let argument = |index| word_argument(args, index);
            let (size_pointer, handle_pointer) = (argument(6), argument(7));
            if argument(2) == 0 || argument(1) >= 4 || size_pointer == 0 || handle_pointer == 0 {
                return Ok(ERROR_INVALID_PARAMETER);
            }
            guest.put(context.process_id, size_pointer, 0)?;
            create(context.process_id, handle_pointer)
        })
    }

    /// Dialogs answer at once, since there is no system UI to show; the title sees the
    /// "UI on, UI off" notifications around them.
    fn register_dialogs(&self) -> Result<(), KernelError> {
        const XAM: &str = "xam.xex";
        const SYSTEM_UI: u32 = 0x0000_0009;
        const SIGNIN_CHANGED: u32 = 0x0000_000A;
        for name in [
            "XamShowSigninUI",
            "XamShowFriendsUI",
            "XamShowMessagesUI",
            "XamShowAchievementsUI",
            "XamShowPlayerReviewUI",
            "XamShowMarketplaceUI",
            "XamShowPlayersUI",
            "XamShowGameInviteUI",
            "XamShowFriendRequestUI",
            "XamShowGamerCardUIForXUID",
        ] {
            let (queues, objects) = (self.notify_queues.clone(), self.objects.clone());
            let profile = self.user_profile.clone();
            self.bind_title_export(XAM, name, move |_, _| {
                broadcast(&queues, &objects, SYSTEM_UI, 1);
                let signed_in = profile
                    .lock()
                    .map_err(|_| STATUS_INVALID_PARAMETER)?
                    .is_some();
                if name == "XamShowSigninUI" && signed_in {
                    broadcast(&queues, &objects, SIGNIN_CHANGED, 1);
                }
                broadcast(&queues, &objects, SYSTEM_UI, 0);
                Ok(0)
            })?;
        }

        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let queues = self.notify_queues.clone();
        // (user, type, flags, total_requested, device_id*, overlapped*)
        self.bind_title_export(XAM, "XamShowDeviceSelectorUI", move |context, args| {
            let (device, overlapped) = (word_argument(args, 4), word_argument(args, 5));
            if overlapped == 0 || device == 0 {
                return Ok(ERROR_INVALID_PARAMETER);
            }
            let pid = context.process_id;
            broadcast(&queues, &objects, SYSTEM_UI, 1);
            guest.put(pid, device, HDD_DEVICE_ID)?;
            complete_xam_overlapped(&guest.0, &objects, pid, overlapped, 0, 0, 0)?;
            broadcast(&queues, &objects, SYSTEM_UI, 0);
            Ok(ERROR_IO_PENDING)
        })?;

        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let queues = self.notify_queues.clone();
        // (user, flags, default*, title*, description*, buffer*, characters, overlapped*):
        // accepts the default text.
        self.bind_title_export(XAM, "XamShowKeyboardUI", move |context, args| {
            let pid = context.process_id;
            let (default, buffer) = (word_argument(args, 2), word_argument(args, 5));
            let (characters, overlapped) = (word_argument(args, 6), word_argument(args, 7));
            if buffer == 0 || characters == 0 {
                return Ok(ERROR_INVALID_PARAMETER);
            }
            broadcast(&queues, &objects, SYSTEM_UI, 1);
            let mut text = Vec::new();
            while default != 0 && text.len() / 2 < characters as usize - 1 {
                let unit = guest.read(pid, default + text.len() as u32, 2)?;
                if unit == [0, 0] {
                    break;
                }
                text.extend_from_slice(&unit);
            }
            let empty = text.is_empty();
            text.extend_from_slice(&[0, 0]);
            guest.write(pid, buffer, &text)?;
            broadcast(&queues, &objects, SYSTEM_UI, 0);
            // Nothing to accept is the same as backing out of the keyboard.
            let extended = if empty { ERROR_CANCELLED } else { 0 };
            if overlapped == 0 {
                return Ok(0);
            }
            complete_xam_overlapped(&guest.0, &objects, pid, overlapped, 0, 0, extended)?;
            Ok(ERROR_IO_PENDING)
        })
    }

    fn register_xam_services(&self) -> Result<(), KernelError> {
        const XAM: &str = "xam.xex";
        // The parts of a Kinect, which is not connected.
        for name in [
            "PsCamDeviceRequest",
            "McaDeviceRequest",
            "DetroitDeviceRequest",
        ] {
            self.bind_title_export("xboxkrnl.exe", name, |_, _| Ok(0xC000_009D))?;
        }
        for (name, value) in [
            // There is no link.
            ("NetDll_inet_addr", u64::from(u32::MAX)),
            // WSAHOST_NOT_FOUND.
            ("NetDll_XNetServerToInAddr", 0x2AF9),
            ("NetDll_XNetUnregisterInAddr", 0),
            // XNET_CONNECT_STATUS_LOST.
            ("NetDll_XNetGetConnectStatus", 3),
            // The screen saver and automatic shutdown do not exist here.
            ("XamEnableInactivityProcessing", 0),
            ("XamResetInactivity", 0),
            ("XamTaskShouldExit", 0),
            ("NetDll_XNetCreateKey", 0),
            ("NetDll_XNetUnregisterKey", 0),
            ("NetDll_XNetDnsRelease", 0),
            ("NetDll_XNetQosRelease", 0),
            ("NetDll_XNetDnsLookup", 0x2AF9),
            ("NetDll_XNetQosLookup", 0x2742),
            // XNET_GET_XNADDR_NONE.
            ("NetDll_XNetGetTitleXnAddr", 1),
            ("NetDll_XNetGetEthernetLinkStatus", 0),
            ("XNetLogonGetTitleID", 0),
            ("XMsgCancelIORequest", 0),
            ("XamLoaderSetLaunchData", 0),
            ("XNotifyPositionUI", 0),
            // English.
            ("XGetLanguage", 1),
            ("XamContentOpenFile", 2),
            // E_FAIL.
            ("XamXStudioRequest", 0x8000_4005),
            ("XamNuiCameraTiltSetCallback", 0),
            // Without voice chat.
            ("XamVoiceIsActiveProcess", 0),
            ("XamVoiceSetMicArrayIdleUsers", 0),
        ] {
            self.bind_title_export(XAM, name, move |_, _| Ok(value))?;
        }
        let guest = Guest(self.processes.clone());
        // (status*): no Kinect is connected.
        self.bind_title_export(XAM, "XamNuiGetDeviceStatus", move |context, args| {
            guest.write(context.process_id, word_argument(args, 0), &[0; 16])?;
            Ok(0xC005_0006)
        })?;
        let guest = Guest(self.processes.clone());
        self.bind_title_export(XAM, "XamGetActiveDashAppInfo", move |context, args| {
            let address = word_argument(args, 0);
            if address != 0 {
                guest.write(context.process_id, address, &[0; 12])?;
            }
            Ok(0)
        })?;
        let (guest, gamepad) = (Guest(self.processes.clone()), self.gamepad.clone());
        // (1, user, flags, capabilities*): those of `XamInputGetCapabilities`, and the USB ids.
        self.bind_title_export(XAM, "XamInputGetCapabilitiesEx", move |context, args| {
            if word_argument(args, 0) > 1 {
                return Ok(0x32);
            }
            let connected = gamepad
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .is_connected();
            let user = word_argument(args, 1);
            if !connected || !(user == 0 || user & 0xFF == 0xFF) {
                return Ok(u64::from(crate::input::ERROR_DEVICE_NOT_CONNECTED));
            }
            let mut capabilities = crate::input::encode_capabilities().to_vec();
            capabilities.extend([0; 12]);
            guest.write(context.process_id, word_argument(args, 3), &capabilities)?;
            Ok(0)
        })?;
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        // (user, title, big_tile, small_tile, enumerate, overlapped*)
        let waits = self.cooperative.clone();
        self.bind_title_export(XAM, "XamWriteGamerTile", move |context, args| {
            let overlapped = word_argument(args, 5);
            if overlapped == 0 {
                // The console writes the picture to the profile's storage, which takes time.
                // RoboBlitz needs it to: it calls this on a thread that deletes its own thread
                // object at the end, while the creator still reads that object after a short
                // sleep. A thread that ends too early leads to a double free.
                if waits.active() {
                    waits.sleep(context.thread_id, GAMER_TILE_WRITE_TIME);
                }
                return Ok(0);
            }
            complete_xam_overlapped(&guest.0, &objects, context.process_id, overlapped, 0, 0, 0)?;
            Ok(ERROR_IO_PENDING)
        })?;
        let (guest, profile) = (Guest(self.processes.clone()), self.user_profile.clone());
        // (user, xuids*, count, are_friends*, overlapped*)
        self.bind_title_export(XAM, "XamUserAreUsersFriends", move |context, args| {
            guest.put(context.process_id, word_argument(args, 3), 0)?;
            let signed_in = profile
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .is_some();
            // A local profile is not logged on to Live.
            Ok(if signed_in { 0x4DD } else { ERROR_NO_SUCH_USER })
        })?;
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let (profile, vfs) = (self.user_profile.clone(), self.vfs.clone());
        let execution_info = self.execution_info_address.clone();
        // (user, content*, is_creator*, creator_xuid*, overlapped*)
        self.bind_title_export(XAM, "XamContentGetCreator", move |context, args| {
            let pid = context.process_id;
            let (is_creator, xuid, overlapped) = (
                word_argument(args, 2),
                word_argument(args, 3),
                word_argument(args, 4),
            );
            if is_creator == 0 {
                return Ok(ERROR_INVALID_PARAMETER);
            }
            let owner = match &*profile.lock().map_err(|_| STATUS_INVALID_PARAMETER)? {
                Some(profile) if word_argument(args, 0) == 0 => profile.xuid,
                _ => return Ok(ERROR_NO_SUCH_USER),
            };
            let title = match *execution_info
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
            {
                Some(address) => guest.word(pid, address + 12)?,
                None => 0,
            };
            // `XCONTENT_DATA`: device, type, 128-character display name, 42-byte file name.
            let content = guest.read(pid, word_argument(args, 1), 306)?;
            let kind = u32::from_be_bytes(content[4..8].try_into().expect("four bytes"));
            let name: String = content[264..]
                .iter()
                .take_while(|byte| **byte != 0)
                .map(|byte| char::from(*byte))
                .collect();
            let package = format!("hdd:\\content\\{owner:016x}\\{title:08x}\\{kind:08x}\\{name}");
            const PATH_NOT_FOUND: u32 = 3;
            let found = vfs.package_exists(&package);
            if found {
                // Saved games belong to whoever holds them; other content to nobody here.
                let own = kind == 1;
                guest.put(pid, is_creator, u32::from(own))?;
                if xuid != 0 {
                    guest.write(pid, xuid, &if own { owner } else { 0 }.to_be_bytes())?;
                }
            }
            if overlapped == 0 {
                return Ok(if found { 0 } else { PATH_NOT_FOUND.into() });
            }
            let (result, extended) = if found {
                (0, 0)
            } else {
                (ERROR_FUNCTION_FAILED, 0x8007_0000 | PATH_NOT_FOUND)
            };
            complete_xam_overlapped(&guest.0, &objects, pid, overlapped, result, 0, extended)?;
            Ok(ERROR_IO_PENDING)
        })?;
        self.register_thumbnails()?;
        let (guest, vfs) = (Guest(self.processes.clone()), self.vfs.clone());
        let next_title = self.next_title.clone();
        // (package path*, name of the executable in it*)
        let launch = move |context: KernelCallContext, args: &[u64]| {
            const FILE_NOT_FOUND: u64 = 2;
            let path = word_argument(args, 0);
            if path == 0 {
                return Ok(ERROR_INVALID_PARAMETER);
            }
            let path = read_guest_c_string(&guest.0, context.process_id, path, 260)?;
            let path = path.replace('/', "\\").to_ascii_lowercase();
            let Some(package) = path
                .strip_prefix("game:\\")
                .or_else(|| path.strip_prefix("d:\\"))
            else {
                return Ok(FILE_NOT_FOUND);
            };
            if !matches!(vfs.query_attributes(&path), Ok((false, _))) {
                return Ok(FILE_NOT_FOUND);
            }
            *next_title.lock().map_err(|_| STATUS_INVALID_PARAMETER)? = Some(package.to_owned());
            Ok(0)
        };
        self.bind_title_export(XAM, "XamContentLaunchImageFromFileInternal", launch)?;
        let processes = self.processes.clone();
        // (flags, size, out*); never freed, titles make a handful of these.
        self.bind_title_export(XAM, "XamAlloc", move |context, args| {
            let size = word_argument(args, 1).max(1).next_multiple_of(16);
            let address = processes
                .allocate_shared_kernel_memory(size as usize, 16, MemoryPermissions::READ_WRITE)
                .map_err(kernel_error_status)?;
            Guest(processes.clone()).put(context.process_id, word_argument(args, 2), address.0)?;
            Ok(0)
        })?;
        self.bind_title_export(XAM, "XamFree", |_, _| Ok(0))
    }

    /// The pictures of saved games.
    fn register_thumbnails(&self) -> Result<(), KernelError> {
        /// The most a package can hold.
        const LARGEST: u32 = 0x3D00;
        const FILE_NOT_FOUND: u32 = 2;
        const INSUFFICIENT_BUFFER: u32 = 122;
        for set in [true, false] {
            let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
            let (profile, vfs) = (self.user_profile.clone(), self.vfs.clone());
            let execution_info = self.execution_info_address.clone();
            // (user, content*, picture*, size (of a read: size*), overlapped*)
            let call = move |context: KernelCallContext, args: &[u64]| {
                let pid = context.process_id;
                let (picture, size, overlapped) = (
                    word_argument(args, 2),
                    word_argument(args, 3),
                    word_argument(args, 4),
                );
                let owner = match &*profile.lock().map_err(|_| STATUS_INVALID_PARAMETER)? {
                    Some(profile) if word_argument(args, 0) == 0 => profile.xuid,
                    _ => return Ok(ERROR_NO_SUCH_USER),
                };
                if set && size > LARGEST {
                    return Ok(X_E_INVALIDARG);
                }
                if !set && size == 0 {
                    return Ok(ERROR_INVALID_PARAMETER);
                }
                let title = match *execution_info
                    .lock()
                    .map_err(|_| STATUS_INVALID_PARAMETER)?
                {
                    Some(address) => guest.word(pid, address + 12)?,
                    None => 0,
                };
                let content = guest.read(pid, word_argument(args, 1), 306)?;
                let kind = u32::from_be_bytes(content[4..8].try_into().expect("four bytes"));
                let name: String = content[264..]
                    .iter()
                    .take_while(|byte| **byte != 0)
                    .map(|byte| char::from(*byte))
                    .collect();
                let package =
                    format!("hdd:\\content\\{owner:016x}\\{title:08x}\\{kind:08x}\\{name}");
                let error = if set {
                    let bytes = guest.read(pid, picture, size as usize)?;
                    if vfs.set_package_thumbnail(&package, bytes) {
                        0
                    } else {
                        FILE_NOT_FOUND
                    }
                } else {
                    let room = guest.word(pid, size)?;
                    let bytes = vfs.package_thumbnail(&package);
                    let length = bytes.as_ref().map_or(0, Vec::len) as u32;
                    guest.put(pid, size, length)?;
                    match bytes {
                        None => FILE_NOT_FOUND,
                        // Only the size was asked for.
                        Some(_) if picture == 0 => 0,
                        Some(_) if room < length => INSUFFICIENT_BUFFER,
                        Some(bytes) => {
                            guest.write(pid, picture, &bytes)?;
                            0
                        }
                    }
                };
                if overlapped == 0 {
                    return Ok(error.into());
                }
                let (result, extended) = match error {
                    0 => (0, 0),
                    error => (ERROR_FUNCTION_FAILED, 0x8007_0000 | error),
                };
                complete_xam_overlapped(&guest.0, &objects, pid, overlapped, result, 0, extended)?;
                Ok(ERROR_IO_PENDING)
            };
            let name = if set {
                "XamContentSetThumbnail"
            } else {
                "XamContentGetThumbnail"
            };
            self.bind_title_export("xam.xex", name, call)?;
        }
        Ok(())
    }

    /// XAM background tasks, and the wait on several handles.
    fn register_tasks_and_waits(&self) -> Result<(), KernelError> {
        const XAM: &str = "xam.xex";
        let (exports, modules) = (self.exports.clone(), self.modules.clone());
        let headers = self.title_xex_headers.clone();
        // (callback, message, options*, handle*): a thread that runs callback(message).
        self.bind_title_export(XAM, "XamTaskSchedule", move |context, args| {
            let stack_size = headers
                .lock()
                .map_err(|_| STATUS_INVALID_PARAMETER)?
                .iter()
                .find(|header| header.key == 0x0002_0200)
                .map_or(0, |header| header.value)
                .max(0x4000);
            let create = modules
                .resolve(
                    "xboxkrnl.exe",
                    &KernelImportSymbol::Name("ExCreateThread".to_owned()),
                )
                .map_err(|_| STATUS_INVALID_PARAMETER)?;
            let (callback, message, handle) = (
                u64::from(word_argument(args, 0)),
                u64::from(word_argument(args, 1)),
                u64::from(word_argument(args, 3)),
            );
            exports.dispatch_syscall_with_context(
                context,
                create.syscall_id,
                &[handle, stack_size.into(), 0, 0, callback, message, 0],
            )
        })?;
        let objects = self.objects.clone();
        self.bind_title_export(XAM, "XamTaskCloseHandle", move |_, args| {
            Ok(objects.close(word_argument(args, 0)).is_ok().into())
        })?;
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let (clock, coop) = (self.clock.clone(), self.cooperative.clone());
        // (count, handles*, type, mode, alertable, timeout*): type 0 waits for all, 1 for any.
        self.bind_title_export(
            "xboxkrnl.exe",
            "NtWaitForMultipleObjectsEx",
            move |context, args| {
                let (pid, thread) = (context.process_id, context.thread_id);
                let (count, kind) = (word_argument(args, 0), word_argument(args, 2));
                if !(1..=64).contains(&count) || kind > 1 {
                    return Err(STATUS_INVALID_PARAMETER);
                }
                let handles: Vec<Handle> = guest
                    .read(pid, word_argument(args, 1), count as usize * 4)?
                    .chunks_exact(4)
                    .map(|word| u32::from_be_bytes(word.try_into().expect("four bytes")))
                    .collect();
                let timeout = nt_timeout_from_guest(&guest.0, &clock, pid, word_argument(args, 5))?;
                let waits = coop.active().then_some(&coop);
                let deadline = waits.and_then(|waits| waits.deadline(thread, timeout));
                let effective = waits.map_or(timeout, |_| Some(Duration::ZERO));
                let result = objects
                    .wait_many(&handles, thread, kind == 0, effective)
                    .map_err(kernel_error_status)?;
                if let Some(waits) = waits {
                    if result == WaitResult::Timeout && !waits.expired(deadline) {
                        waits.retry_when_signaled(&objects, thread, &handles, kind == 0);
                    } else {
                        waits.finish(thread);
                    }
                }
                Ok(match result {
                    WaitResult::Signaled(index) if kind == 1 => index as u64,
                    other => u64::from(wait_result_status(other) as u32),
                })
            },
        )
    }

    /// (signal, wait, mode, alertable, timeout*): signals one object and waits for the other, so
    /// that nothing comes between the two.
    fn register_signal_and_wait(&self) -> Result<(), KernelError> {
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let (clock, coop) = (self.clock.clone(), self.cooperative.clone());
        // Threads that repeat the call because of the wait: their signal is given.
        let signaled = Mutex::new(FastSet::default());
        self.bind_title_export(
            "xboxkrnl.exe",
            "NtSignalAndWaitForSingleObjectEx",
            move |context, args| {
                let thread = context.thread_id;
                let (signal, wait) = (word_argument(args, 0), word_argument(args, 1));
                let mut signaled = signaled.lock().map_err(|_| STATUS_INVALID_PARAMETER)?;
                if signaled.insert(thread) {
                    let given = objects
                        .set_event(signal)
                        .map(drop)
                        .or_else(|_| objects.release_semaphore(signal, 1).map(drop))
                        .or_else(|_| objects.release_mutant(signal, thread).map(drop));
                    if let Err(error) = given {
                        signaled.remove(&thread);
                        return Err(kernel_error_status(error));
                    }
                }
                let timeout = word_argument(args, 4);
                let timeout = nt_timeout_from_guest(&guest.0, &clock, context.process_id, timeout)?;
                if !coop.active() {
                    signaled.remove(&thread);
                    drop(signaled);
                    let result = objects.wait_one(wait, thread, timeout);
                    let result = result.map_err(kernel_error_status)?;
                    return Ok(u64::from(wait_result_status(result) as u32));
                }
                let deadline = coop.deadline(thread, timeout);
                let result = objects.wait_one(wait, thread, Some(Duration::ZERO));
                if matches!(result, Ok(WaitResult::Timeout)) && !coop.expired(deadline) {
                    coop.retry_when_signaled(&objects, thread, &[wait], false);
                } else {
                    signaled.remove(&thread);
                    coop.finish(thread);
                }
                let result = result.map_err(kernel_error_status)?;
                Ok(u64::from(wait_result_status(result) as u32))
            },
        )
    }

    fn register_string_helpers(&self) -> Result<(), KernelError> {
        const KERNEL: &str = "xboxkrnl.exe";
        // Objects live until their handle is closed, so references are not counted.
        self.bind_title_export(KERNEL, "ObReferenceObject", |_, _| Ok(0))?;
        self.bind_title_export(KERNEL, "RtlUpcaseUnicodeChar", |_, args| {
            let unit = word_argument(args, 0) as u16;
            let mut upper = char::from_u32(unit.into())
                .into_iter()
                .flat_map(char::to_uppercase);
            Ok(match (upper.next(), upper.next()) {
                (Some(one), None) if u32::from(one) <= 0xFFFF => u32::from(one).into(),
                _ => unit.into(),
            })
        })?;
        let guest = Guest(self.processes.clone());
        // (record*): code, flags, nested*, address, count, information[15]. There is no unwinding
        // to a handler, so the title goes on after the call, as in Canary.
        self.bind_title_export(KERNEL, "RtlRaiseException", move |context, args| {
            const SET_THREAD_NAME: u32 = 0x406D_1388;
            let record = guest.read(context.process_id, word_argument(args, 0), 0x20)?;
            let words: Vec<u32> = record
                .chunks_exact(4)
                .map(|word| u32::from_be_bytes(word.try_into().expect("four bytes")))
                .collect();
            if words[0] != SET_THREAD_NAME {
                eprintln!(
                    "title: raised exception 0x{:08X} at 0x{:08X} on thread {}, information {:08X?}; not unwound",
                    words[0], words[3], context.thread_id, &words[5..]
                );
            }
            Ok(0)
        })?;
        let guest = Guest(self.processes.clone());
        // (text*, length, text*, length, ignore_case); length -1 measures the text.
        self.bind_title_export(KERNEL, "RtlCompareStringN", move |context, args| {
            let text = |at: usize| -> Result<Vec<u8>, NtStatus> {
                let (address, length) = (word_argument(args, at), word_argument(args, at + 1));
                if length != u32::MAX {
                    return guest.read(context.process_id, address, length as usize);
                }
                let mut bytes = Vec::new();
                loop {
                    let next = address.wrapping_add(bytes.len() as u32);
                    match guest.read(context.process_id, next, 1)?[0] {
                        0 => return Ok(bytes),
                        byte => bytes.push(byte),
                    }
                }
            };
            Ok(compare_strings(&text(0)?, &text(2)?, word_argument(args, 4) != 0) as u32 as u64)
        })?;
        Ok(())
    }

    /// Timers and mutants titles create through handles rather than in their own memory.
    fn register_handle_objects(&self) -> Result<(), KernelError> {
        const KERNEL: &str = "xboxkrnl.exe";
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        // (handle*, attributes*, initial_owner)
        self.bind_title_export(KERNEL, "NtCreateMutant", move |context, args| {
            let owner = (word_argument(args, 2) & 0xFF != 0).then_some(context.thread_id);
            let handle = objects
                .create_mutant(owner, None)
                .map_err(kernel_error_status)?;
            guest.put(context.process_id, word_argument(args, 0), handle)?;
            Ok(0)
        })?;
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        // (handle, previous_count*)
        self.bind_title_export(KERNEL, "NtReleaseMutant", move |context, args| {
            let handle = word_argument(args, 0);
            Ok(match objects.release_mutant(handle, context.thread_id) {
                Ok(_) => {
                    guest.put(context.process_id, word_argument(args, 1), 0)?;
                    0
                }
                Err(KernelError::InvalidHandle) => STATUS_INVALID_HANDLE as u32 as u64,
                Err(_) => STATUS_MUTANT_NOT_OWNED,
            })
        })?;
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        // (handle*, attributes*, type): 0 = notification (manual reset), 1 = synchronization.
        self.bind_title_export(KERNEL, "NtCreateTimer", move |context, args| {
            let handle = objects
                .create_timer(word_argument(args, 2) == 0, None)
                .map_err(kernel_error_status)?;
            guest.put(context.process_id, word_argument(args, 0), handle)?;
            Ok(0)
        })?;
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        let clock = self.clock.clone();
        // (handle, due_time*, routine, mode, argument, resume, period_ms, state*)
        self.bind_title_export(KERNEL, "NtSetTimerEx", move |context, args| {
            let pid = context.process_id;
            let due_after = nt_timeout_from_guest(&guest.0, &clock, pid, word_argument(args, 1))?
                .ok_or(STATUS_INVALID_PARAMETER)?;
            let period = clock.scale_guest_millis(word_argument(args, 6));
            let period = (period != 0).then(|| Duration::from_millis(u64::from(period)));
            let handle = word_argument(args, 0);
            let armed = objects.timer_armed(handle).map_err(kernel_error_status)?;
            objects
                .arm_timer(handle, due_after, period)
                .map_err(kernel_error_status)?;
            guest.put(pid, word_argument(args, 7), u32::from(armed))?;
            Ok(0)
        })?;
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        // (handle, state*)
        self.bind_title_export(KERNEL, "NtCancelTimer", move |context, args| {
            objects
                .cancel_timer(word_argument(args, 0))
                .map_err(kernel_error_status)?;
            guest.put(context.process_id, word_argument(args, 1), 0)?;
            Ok(0)
        })?;
        let (guest, objects) = (Guest(self.processes.clone()), self.objects.clone());
        // (handle, state*): releases whoever waits at this moment.
        self.bind_title_export(KERNEL, "NtPulseEvent", move |context, args| {
            let handle = word_argument(args, 0);
            let previous = objects.set_event(handle).map_err(kernel_error_status)?;
            objects.reset_event(handle).map_err(kernel_error_status)?;
            guest.put(context.process_id, word_argument(args, 1), previous.into())?;
            Ok(0)
        })?;
        let locks = self.spin_locks.clone();
        self.bind_title_export(
            KERNEL,
            "KeTryToAcquireSpinLockAtRaisedIrql",
            move |context, args| {
                locks
                    .try_acquire(&context, word_argument(args, 0))
                    .map(u64::from)
            },
        )?;
        let guest = Guest(self.processes.clone());
        // (file, status_block*, info*, length, class)
        self.bind_title_export(
            KERNEL,
            "NtQueryVolumeInformationFile",
            move |context, args| {
                const TOTAL_UNITS: u64 = 0x40_0000;
                let pid = context.process_id;
                let (status_block, info, length) = (
                    word_argument(args, 1),
                    word_argument(args, 2),
                    word_argument(args, 3) as usize,
                );
                let data = match word_argument(args, 4) {
                    // Volume: no creation time, serial or label.
                    1 => vec![0; 24],
                    // Size: 4 GiB units of 32 sectors of 512 bytes, half of them free.
                    3 => {
                        let mut data = Vec::new();
                        data.extend_from_slice(&TOTAL_UNITS.to_be_bytes());
                        data.extend_from_slice(&(TOTAL_UNITS / 2).to_be_bytes());
                        data.extend_from_slice(&32_u32.to_be_bytes());
                        data.extend_from_slice(&512_u32.to_be_bytes());
                        data
                    }
                    // Device: unknown type.
                    4 => vec![0, 0, 0, 0x22, 0, 0, 0, 0],
                    // Attributes: 42-character names on FATX.
                    5 => {
                        let mut data = vec![0, 0, 0, 0, 0, 0, 0, 42, 0, 0, 0, 4];
                        data.extend_from_slice(b"FATX");
                        data
                    }
                    _ => return Ok(0xC000_0003),
                };
                if length < data.len() {
                    return Ok(0xC000_0004);
                }
                guest.write(pid, info, &data)?;
                guest.put(pid, status_block, 0)?;
                if status_block != 0 {
                    guest.put(pid, status_block + 4, data.len() as u32)?;
                }
                Ok(0)
            },
        )?;
        // Volumes are resolved by name in the VFS, so links have nothing to redirect.
        self.bind_title_export(KERNEL, "ObCreateSymbolicLink", |_, _| Ok(0))?;
        self.bind_title_export(KERNEL, "ObDeleteSymbolicLink", |_, _| Ok(0))?;
        self.bind_title_export(KERNEL, "XAudioGetVoiceCategoryVolumeChangeMask", {
            let guest = Guest(self.processes.clone());
            move |context, args| {
                guest.put(context.process_id, word_argument(args, 1), 0)?;
                Ok(0)
            }
        })?;
        // (handle, copy*, options). The copy is the same handle, which then has to be closed
        // twice.
        let guest = Guest(self.processes.clone());
        let (vfs, objects) = (self.vfs.clone(), self.objects.clone());
        let threads = self.guest_objects.clone();
        self.bind_title_export(KERNEL, "NtDuplicateObject", move |context, args| {
            const CURRENT_THREAD: u32 = 0xFFFF_FFFE;
            const CLOSE_SOURCE: u32 = 1;
            let mut handle = word_argument(args, 0);
            if handle == 0 {
                return Ok(STATUS_OBJECT_TYPE_MISMATCH);
            }
            let source = handle;
            if source == CURRENT_THREAD {
                let threads = threads.lock().map_err(|_| STATUS_NOT_SUPPORTED)?;
                handle = threads
                    .threads
                    .get(&context.thread_id)
                    .copied()
                    .unwrap_or(source);
            }
            let moved = word_argument(args, 2) & CLOSE_SOURCE != 0 && source != CURRENT_THREAD;
            if !moved && handle != CURRENT_THREAD {
                if vfs.owns_handle(handle) {
                    vfs.duplicate(handle)?;
                } else {
                    objects.duplicate(handle).map_err(kernel_error_status)?;
                }
            }
            guest.put(context.process_id, word_argument(args, 1), handle)?;
            Ok(0)
        })
    }

    /// Stacks titles make for themselves and switch to.
    fn register_kernel_stacks(&self) -> Result<(), KernelError> {
        const KERNEL: &str = "xboxkrnl.exe";
        let processes = self.processes.clone();
        // (size, debug): the end of the stack, where it starts to be used.
        self.bind_title_export(KERNEL, "MmCreateKernelStack", move |context, args| {
            let size = word_argument(args, 0).next_multiple_of(0x1000);
            let access = MemoryPermissions::READ_WRITE;
            let base = processes
                .allocate_memory(context.process_id, None, size as usize, 0x1_0000, access)
                .map_err(|_| STATUS_NO_MEMORY)?;
            Ok(u64::from(base.0 + size))
        })?;
        let processes = self.processes.clone();
        // (end, start)
        self.bind_title_export(KERNEL, "MmDeleteKernelStack", move |context, args| {
            let base = GuestAddress(word_argument(args, 1));
            processes
                .release_reserved_memory(context.process_id, base)
                .map(|_| 0)
                .map_err(|_| STATUS_INVALID_PARAMETER)
        })?;
        // (stack pointer, thread*, allocation, base, limit). The caller then goes on with the new
        // stack pointer: see `complete_trap_unsaved`.
        let guest = Guest(self.processes.clone());
        self.bind_title_export(KERNEL, "KeSetCurrentStackPointers", move |context, args| {
            let process = context.process_id;
            let thread = word_argument(args, 1);
            let [allocation, base, limit] = std::array::from_fn(|at| word_argument(args, at + 2));
            for (offset, value) in [(0x5C, base), (0x60, limit), (0xD0, allocation)] {
                guest.put(process, thread + offset, value)?;
            }
            Ok(0)
        })
    }

    fn register_time_conversions(&self) -> Result<(), KernelError> {
        const KERNEL: &str = "xboxkrnl.exe";
        let guest = Guest(self.processes.clone());
        // (time*, fields*)
        self.bind_title_export(KERNEL, "RtlTimeToTimeFields", move |context, args| {
            let time = guest.read(context.process_id, word_argument(args, 0), 8)?;
            let time = i64::from_be_bytes(time.try_into().expect("eight bytes"));
            let bytes: Vec<u8> = time_fields(time)
                .iter()
                .flat_map(|field| field.to_be_bytes())
                .collect();
            guest.write(context.process_id, word_argument(args, 1), &bytes)?;
            Ok(0)
        })?;
        let guest = Guest(self.processes.clone());
        // (fields*, time*)
        self.bind_title_export(KERNEL, "RtlTimeFieldsToTime", move |context, args| {
            let bytes = guest.read(context.process_id, word_argument(args, 0), 14)?;
            let fields = std::array::from_fn(|index| {
                u16::from_be_bytes([bytes[index * 2], bytes[index * 2 + 1]])
            });
            let Some(time) = time_from_fields(fields) else {
                return Ok(0);
            };
            guest.write(
                context.process_id,
                word_argument(args, 1),
                &time.to_be_bytes(),
            )?;
            Ok(1)
        })?;
        let guest = Guest(self.processes.clone());
        let processes = self.processes.clone();
        // (ansi*, unicode*, allocate): both are {length u16, capacity u16, buffer*}.
        self.bind_title_export(
            KERNEL,
            "RtlUnicodeStringToAnsiString",
            move |context, args| {
                let pid = context.process_id;
                let (target, source) = (word_argument(args, 0), word_argument(args, 1));
                let header = guest.read(pid, source, 8)?;
                let length = usize::from(u16::from_be_bytes([header[0], header[1]])) / 2;
                let wide = guest.word(pid, source + 4)?;
                let mut text: Vec<u8> = guest
                    .read(pid, wide, length * 2)?
                    .chunks_exact(2)
                    .map(|unit| if unit[0] == 0 { unit[1] } else { b'?' })
                    .collect();
                let mut status = 0;
                let buffer = if word_argument(args, 2) & 0xFF != 0 {
                    let buffer = processes
                        .allocate_shared_kernel_memory(
                            (length + 1).next_multiple_of(16),
                            16,
                            MemoryPermissions::READ_WRITE,
                        )
                        .map_err(kernel_error_status)?;
                    guest.write(pid, target + 2, &(length as u16 + 1).to_be_bytes())?;
                    guest.put(pid, target + 4, buffer.0)?;
                    buffer.0
                } else {
                    let header = guest.read(pid, target, 4)?;
                    let capacity = usize::from(u16::from_be_bytes([header[2], header[3]]));
                    if capacity < length + 1 {
                        text.truncate(capacity.saturating_sub(1));
                        status = 0x8000_0005; // STATUS_BUFFER_OVERFLOW
                    }
                    guest.word(pid, target + 4)?
                };
                guest.write(pid, target, &(text.len() as u16).to_be_bytes())?;
                text.push(0);
                guest.write(pid, buffer, &text)?;
                Ok(status)
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_and_wait_signals_once_however_often_the_wait_is_repeated() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        kernel.cooperative.enabled.store(true, Ordering::Release);
        let signal = kernel.objects.create_semaphore(0, 10, None).unwrap();
        let wait = kernel.objects.create_event(false, false, None).unwrap();
        let name = KernelImportSymbol::Name("NtSignalAndWaitForSingleObjectEx".to_owned());
        let id = kernel
            .modules
            .resolve("xboxkrnl.exe", &name)
            .unwrap()
            .syscall_id;
        let context = KernelCallContext {
            process_id,
            thread_id: 7,
        };
        let call = || {
            let arguments = [u64::from(signal), u64::from(wait), 1, 0, 0];
            kernel
                .exports
                .dispatch_syscall_with_context(context, id, &arguments)
        };
        for _ in 0..3 {
            call().unwrap();
            assert!(kernel.cooperative.take_retry(7));
        }
        kernel.objects.set_event(wait).unwrap();
        assert_eq!(call(), Ok(0));
        assert!(!kernel.cooperative.take_retry(7));
        assert_eq!(kernel.objects.release_semaphore(signal, 1), Ok(1));
    }

    #[test]
    fn a_box_waits_for_the_answer_of_the_player() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 7,
        };
        let page = GuestAddress(0x4000_0000);
        let access = MemoryPermissions::READ_WRITE;
        let memory = &kernel.processes;
        memory
            .allocate_memory(process_id, Some(page), 0x1000, 0x1000, access)
            .unwrap();
        kernel.set_user_profile(Some(UserProfile {
            gamertag: "P".to_owned(),
            xuid: 0xE000_0000_0000_0001,
        }));
        let base = u64::from(page.0);
        let call = |name: &str, arguments: &[u64]| {
            let name = KernelImportSymbol::Name(name.to_owned());
            let id = kernel.modules.resolve("xam.xex", &name);
            let id = id.unwrap().syscall_id;
            let exports = &kernel.exports;
            exports.dispatch_syscall_with_context(context, id, arguments)
        };
        // Two buttons with empty labels, the first in focus.
        for button in [0_u32, 4] {
            memory
                .write_memory(process_id, GuestAddress(page.0 + 0x100 + button), page.0)
                .unwrap();
        }
        let (result, overlapped) = (GuestAddress(page.0 + 0x200), GuestAddress(page.0 + 0x300));
        let word = |address| memory.read_memory(process_id, address).unwrap();
        let (list, result_at) = (base + 0x100, result.0.into());
        let arguments = [0, base, base, 2, list, 1, 0, result_at, overlapped.0.into()];
        // Nobody shows it: the selected button counts.
        assert_eq!(
            call("XamShowMessageBoxUI", &arguments),
            Ok(ERROR_IO_PENDING)
        );
        assert_eq!((word(overlapped), word(result)), (0, 1));
        assert_eq!(kernel.message_box(), None);
        kernel.show_message_boxes();
        assert_eq!(
            call("XamShowMessageBoxUI", &arguments),
            Ok(ERROR_IO_PENDING)
        );
        assert_eq!(word(overlapped), ERROR_IO_PENDING as u32);
        let shown = kernel.message_box().unwrap();
        assert_eq!((shown.buttons.len(), shown.focus), (2, 1));
        // One at a time.
        assert_eq!(
            call("XamShowMessageBoxUI", &arguments),
            Ok(ERROR_ACCESS_DENIED)
        );
        kernel.answer_message_box(Some(0));
        assert_eq!((word(overlapped), word(result)), (0, 0));
        assert_eq!(kernel.message_box(), None);
        assert_eq!(
            call("XamShowMessageBoxUI", &arguments),
            Ok(ERROR_IO_PENDING)
        );
        kernel.answer_message_box(None);
        assert_eq!(word(overlapped), 0x4C7);
    }

    /// Titles put the zone of the clock together from these, and take UTC if one is missing.
    #[test]
    fn the_settings_of_the_clock_are_all_there() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 7,
        };
        let page = GuestAddress(0x4000_0000);
        let memory = &kernel.processes;
        memory
            .allocate_memory(
                process_id,
                Some(page),
                0x1000,
                0x1000,
                MemoryPermissions::READ_WRITE,
            )
            .unwrap();
        kernel.time_zone_bias.store(180, Ordering::Relaxed);
        let base = u64::from(page.0);
        let symbol = KernelImportSymbol::Name("ExGetXConfigSetting".to_owned());
        let read = |setting: u64| {
            let arguments = [3, setting, base, 4, base + 8];
            let id = kernel.modules.resolve("xboxkrnl.exe", &symbol);
            let id = id.unwrap().syscall_id;
            let status = kernel
                .exports
                .dispatch_syscall_with_context(context, id, &arguments);
            assert_eq!(status, Ok(0), "setting {setting}");
            memory.read_memory(process_id, page).unwrap()
        };
        assert_eq!(read(1), 180);
        for setting in 2..=7 {
            assert_eq!(read(setting), 0);
        }
        // English, and no daylight time on top of the bias.
        assert_eq!(read(9), 1);
        assert_eq!(read(12) & 2, 2);
    }

    #[test]
    fn a_saved_game_keeps_its_picture() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 7,
        };
        let page = GuestAddress(0x4000_0000);
        let access = MemoryPermissions::READ_WRITE;
        let memory = &kernel.processes;
        memory
            .allocate_memory(process_id, Some(page), 0x1000, 0x1000, access)
            .unwrap();
        kernel.set_user_profile(Some(UserProfile {
            gamertag: "P".to_owned(),
            xuid: 0xE000_0000_0000_0001,
        }));
        let base = u64::from(page.0);
        let (picture, size, overlapped) = (base + 0x200, base + 0x300, base + 0x400);
        let mut data = vec![0_u8; 306];
        data[7] = 1;
        data[264..269].copy_from_slice(b"slot1");
        let write = |address: u64, bytes: &[u8]| {
            let address = GuestAddress(address as u32);
            memory
                .write_guest_bytes(process_id, address, bytes)
                .unwrap();
        };
        let word = |address: u64| {
            let address = GuestAddress(address as u32);
            memory.read_memory(process_id, address).unwrap()
        };
        write(base, &data);
        write(picture, b"PNG!");
        let call = |name: &str, arguments: &[u64]| {
            let name = KernelImportSymbol::Name(name.to_owned());
            let id = kernel.modules.resolve("xam.xex", &name);
            let id = id.unwrap().syscall_id;
            let exports = &kernel.exports;
            exports.dispatch_syscall_with_context(context, id, arguments)
        };
        let (set, get) = ("XamContentSetThumbnail", "XamContentGetThumbnail");
        // No such package: the call is pending all the same, and its result says why.
        let arguments = [0, base, picture, 4, overlapped];
        assert_eq!(call(set, &arguments), Ok(ERROR_IO_PENDING));
        assert_eq!(word(overlapped), ERROR_FUNCTION_FAILED);
        assert_eq!(word(overlapped + 0x18), 0x8007_0002);
        let package = "hdd:\\content\\e000000000000001\\00000000\\00000001\\slot1";
        kernel.vfs.create_package(package, false).unwrap();
        assert_eq!(call(set, &arguments), Ok(ERROR_IO_PENDING));
        assert_eq!(word(overlapped), 0);
        write(picture, &[0; 4]);
        write(size, &2_u32.to_be_bytes());
        assert_eq!(call(get, &[0, base, 0, size, 0]), Ok(0));
        assert_eq!(word(size), 4);
        write(size, &2_u32.to_be_bytes());
        assert_eq!(call(get, &[0, base, picture, size, 0]), Ok(122));
        assert_eq!(call(get, &[0, base, picture, size, 0]), Ok(0));
        assert_eq!(word(picture), u32::from_be_bytes(*b"PNG!"));
    }

    #[test]
    fn a_duplicated_handle_survives_the_first_close() {
        let kernel = KernelRuntime::new().unwrap();
        let process_id = kernel.create_process(1, 0x8200_0000, 0x8200_1000).unwrap();
        let context = KernelCallContext {
            process_id,
            thread_id: 7,
        };
        let page = GuestAddress(0x4000_0000);
        let access = MemoryPermissions::READ_WRITE;
        kernel
            .processes
            .allocate_memory(process_id, Some(page), 0x1000, 0x1000, access)
            .unwrap();
        let call = |name: &str, arguments: &[u64]| {
            let name = KernelImportSymbol::Name(name.to_owned());
            let id = kernel.modules.resolve("xboxkrnl.exe", &name);
            let id = id.unwrap().syscall_id;
            let exports = &kernel.exports;
            exports.dispatch_syscall_with_context(context, id, arguments)
        };
        let event = u64::from(kernel.objects.create_event(true, true, None).unwrap());
        assert_eq!(call("NtDuplicateObject", &[event, page.0.into(), 0]), Ok(0));
        let copy = kernel.processes.read_memory(process_id, page).unwrap();
        assert_eq!(call("NtClose", &[copy.into()]), Ok(0));
        assert_eq!(call("NtSetEvent", &[event, 0]), Ok(0));
        assert_eq!(call("NtClose", &[event]), Ok(0));
        assert!(call("NtClose", &[event]).is_err());
        assert!(call("NtDuplicateObject", &[event, page.0.into(), 0]).is_err());
    }

    #[test]
    fn strings_compare_by_content_then_length() {
        assert_eq!(compare_strings(b"Audio", b"aUDIO", true), 0);
        assert!(compare_strings(b"Audio", b"audio", false) < 0);
        assert!(compare_strings(b"abc", b"ab", false) > 0);
    }

    #[test]
    fn times_convert_both_ways() {
        // 2006-11-07 12:34:56.789, a Tuesday.
        let fields = [2006, 11, 7, 12, 34, 56, 789];
        let time = time_from_fields(fields).unwrap();
        assert_eq!(time, 128_073_764_967_890_000);
        assert_eq!(time_fields(time), [2006, 11, 7, 12, 34, 56, 789, 2]);
        assert_eq!(time_fields(0), [1601, 1, 1, 0, 0, 0, 0, 1]);
        assert_eq!(time_from_fields([2007, 2, 29, 0, 0, 0, 0]), None);
    }
}
