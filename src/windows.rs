//! The few calls into Windows itself: message boxes, the console a command
//! line run is printed to, and the `Run` key that opens the app at sign-in.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::process::Command;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The value the installer writes too; both have to agree on it.
const RUN_VALUE: &str = "stt-md";

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text).encode_wide().chain(std::iter::once(0)).collect()
}

/// A modal box with an OK button. Blocks until it is closed.
pub fn message_box(title: &str, text: &str, error: bool) {
    let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
    let (title, text) = (wide(title), wide(text));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe {
        MessageBoxW(std::ptr::null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | icon | MB_SETFOREGROUND | MB_TOPMOST);
    }
}

/// The app is built without a console of its own, so a double click opens
/// no black window. Run from a terminal (`stt-md --selftest`, `stt-md
/// status`) it borrows that terminal's console to print to.
pub fn attach_parent_console() -> bool {
    // SAFETY: no arguments to get wrong; failing only means there is none.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) != 0 }
}

/// A command that runs without flashing a console window.
pub fn hidden(program: &str) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// What the `Run` key should hold to open this very executable.
fn run_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\"", exe.display()))
}

/// Whether the app opens when the user signs in.
pub fn opens_at_login() -> bool {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let mut size: u32 = 0;
    // SAFETY: asking for the size only, with a null buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    status == ERROR_SUCCESS && size > 2
}

pub fn set_opens_at_login(on: bool) -> anyhow::Result<()> {
    let (key, value) = (wide(RUN_KEY), wide(RUN_VALUE));
    let status = if on {
        let command = run_command().ok_or_else(|| anyhow::anyhow!("no se sabe dónde está stt-md.exe"))?;
        let data = wide(&command);
        // SAFETY: `data` is a NUL-terminated UTF-16 string whose size in
        // bytes, terminator included, is what is passed.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        }
    } else {
        // SAFETY: plain strings, NUL-terminated.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
        // Already gone is what was asked for.
        if status == windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND { ERROR_SUCCESS } else { status }
    };
    anyhow::ensure!(status == ERROR_SUCCESS, "el registro respondió con el error {status}");
    Ok(())
}
