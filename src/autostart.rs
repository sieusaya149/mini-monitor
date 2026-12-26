//! "Start with Windows": a value under the `Run` key of the current user, so no administrator rights are needed.
use crate::sample::wide;
use std::{env, ptr};
use windows_sys::Win32::{Foundation::ERROR_SUCCESS, System::Registry::*};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "mini-monitor";

/// The quoted path of this program.
fn command() -> Option<Vec<u16>> {
    Some(wide(&format!("\"{}\"", env::current_exe().ok()?.display())))
}

/// True if Windows starts this very file; an entry for a copy elsewhere does not count.
pub fn is_enabled() -> bool {
    let mut found = [0u16; 1024];
    let mut bytes = size_of_val(&found) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(RUN_KEY).as_ptr(),
            wide(VALUE).as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            found.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    status == ERROR_SUCCESS && command().is_some_and(|c| found.starts_with(&c))
}

pub fn set_enabled(on: bool) {
    let (key, value) = (wide(RUN_KEY), wide(VALUE));
    unsafe {
        if !on {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr());
        } else if let Some(command) = command() {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                command.as_ptr().cast(),
                size_of_val(command.as_slice()) as u32,
            );
        }
    }
}
