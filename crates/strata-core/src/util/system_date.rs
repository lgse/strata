// SPDX-License-Identifier: MIT

//! Read LC_TIME without changing the process locale or Strata's UI language.
#![expect(unsafe_code, reason = "libc's per-locale time formatting API")]

use std::{
    ffi::{CStr, CString},
    ptr,
};

struct TimeLocale(libc::locale_t);

impl TimeLocale {
    fn from_environment() -> Self {
        // SAFETY: an empty C string asks libc to resolve LC_ALL, LC_TIME, then LANG.
        Self(unsafe { libc::newlocale(libc::LC_TIME_MASK, c"".as_ptr(), ptr::null_mut()) })
    }
}

impl Drop for TimeLocale {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: this thread owns the locale returned by newlocale.
            unsafe { libc::freelocale(self.0) };
        }
    }
}

pub(super) fn format(date: &glib::DateTime) -> Option<String> {
    thread_local! { static LOCALE: TimeLocale = TimeLocale::from_environment(); }
    // Many locales print the zone in %X, so it has to outlive the call.
    let zone = CString::new(date.timezone_abbreviation().as_str()).ok()?;
    let fields = fields(date, &zone);
    LOCALE.with(|locale| {
        if locale.0.is_null() {
            return None;
        }
        let mut out = [0u8; 512];
        // SAFETY: the fields and their zone live through the call, the format is NUL-terminated,
        // the buffer has the supplied capacity and the locale is valid on this thread.
        let len = unsafe {
            libc::strftime_l(
                out.as_mut_ptr().cast(),
                out.len(),
                c"%x %X".as_ptr(),
                &fields,
                locale.0,
            )
        };
        (len != 0)
            .then(|| String::from_utf8(out[..len].to_vec()).ok())
            .flatten()
    })
}

/// Taken from `date` rather than `localtime_r`, which keeps the timezone the process started in.
fn fields(date: &glib::DateTime, zone: &CStr) -> libc::tm {
    let (year, month, day) = date.ymd();
    libc::tm {
        tm_sec: date.second(),
        tm_min: date.minute(),
        tm_hour: date.hour(),
        tm_mday: day,
        tm_mon: month - 1,
        tm_year: year - 1900,
        tm_wday: date.day_of_week() % 7,
        tm_yday: date.day_of_year() - 1,
        tm_isdst: i32::from(date.is_daylight_savings()),
        tm_gmtoff: date.utc_offset().as_seconds(),
        tm_zone: zone.as_ptr(),
    }
}
