//! The host's time zone.
#![allow(unsafe_code)]

/// Minutes to add to the host's local time of now to get UTC.
pub(crate) fn minutes_to_utc() -> i32 {
    // SAFETY: both pointers are to locals; `localtime_r` fills `local` or returns null.
    let seconds_east = unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut local: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut local).is_null() {
            return 0;
        }
        local.tm_gmtoff
    };
    (-seconds_east / 60) as i32
}
