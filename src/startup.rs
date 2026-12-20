use std::{io, os::windows::ffi::OsStrExt, path::Path, ptr::null_mut};
use windows_sys::{
    Win32::{Foundation::*, System::Registry::*},
    core::{PCWSTR, w},
};

const RUN: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const NAME: PCWSTR = w!("PZap");

fn command(exe: &Path) -> Vec<u16> {
    "\"".encode_utf16()
        .chain(exe.as_os_str().encode_wide())
        .chain("\" --tray\0".encode_utf16())
        .collect()
}

pub fn enabled(exe: &Path) -> io::Result<bool> {
    let mut value = [0u16; 261];
    let mut bytes = size_of_val(&value) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    match result {
        ERROR_SUCCESS => Ok(value[..bytes as usize / 2] == command(exe)),
        ERROR_FILE_NOT_FOUND => Ok(false),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

pub fn set(exe: &Path, enable: bool) -> io::Result<()> {
    let result = if enable {
        let value = command(exe);
        if value.len() > 261 {
            return Err(io::Error::other(
                "Move PZap to a shorter path and try again.",
            ));
        }
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ,
                value.as_ptr().cast(),
                size_of_val(value.as_slice()) as u32,
            )
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) }
    };
    match result {
        ERROR_SUCCESS => Ok(()),
        ERROR_FILE_NOT_FOUND if !enable => Ok(()),
        code => Err(io::Error::from_raw_os_error(code as i32)),
    }
}

#[test]
fn startup_quotes_the_executable_and_opens_in_the_tray() {
    let path = Path::new(r"C:\My Apps\テスト\PZap.exe");
    assert_eq!(
        String::from_utf16(&command(path)).unwrap(),
        "\"C:\\My Apps\\テスト\\PZap.exe\" --tray\0"
    );
}
