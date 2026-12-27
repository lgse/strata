// SPDX-License-Identifier: MIT

//! Read LC_TIME without changing the process locale or Strata's UI language.
#![expect(unsafe_code, reason = "libc's per-locale time formatting API")]

use std::ptr;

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
    LOCALE.with(|locale| {
        if locale.0.is_null() {
            return None;
        }
        let mut out = [0u8; 512];
        let seconds = libc::time_t::try_from(date.to_unix()).ok()?;
        let mut local = std::mem::MaybeUninit::uninit();
        // SAFETY: local points to writable storage for one tm, initialized on success.
        if unsafe { libc::localtime_r(&seconds, local.as_mut_ptr()) }.is_null() {
            return None;
        }
        // SAFETY: local is initialized, the format is NUL-terminated, the buffer has
        // the supplied capacity and the locale lives through the call.
        let len = unsafe {
            libc::strftime_l(
                out.as_mut_ptr().cast(),
                out.len(),
                c"%x %X".as_ptr(),
                local.as_ptr(),
                locale.0,
            )
        };
        (len != 0)
            .then(|| String::from_utf8(out[..len].to_vec()).ok())
            .flatten()
    })
}
