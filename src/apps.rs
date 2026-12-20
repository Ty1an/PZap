use std::{
    ptr::{null, null_mut},
    sync::{Arc, OnceLock, mpsc},
};
use windows::{
    Win32::{System::Com::*, UI::Shell::*},
    core::Result,
};
use windows_sys::Win32::{
    Foundation::*,
    UI::{Shell as shell, WindowsAndMessaging::*},
};

#[derive(Default)]
pub struct Program {
    pub name: String,
    // Keep the Shell's absolute item identifier, including packaged apps and shortcuts.
    pub id: Vec<u8>,
    pub icon: OnceLock<Icon>,
}

pub struct Icon(pub isize);
impl Drop for Icon {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                DestroyIcon(self.0 as HICON);
            }
        }
    }
}

pub const READY: u32 = WM_APP + 3;
pub const ICON_READY: u32 = WM_APP + 4;
pub const CHANGED: u32 = WM_APP + 8;
pub const RESCAN_TIMER: usize = 4;

// Traditional installers add shortcuts to either Start menu. Packaged apps
// can instead appear directly in the Shell's virtual Applications folder.
#[derive(Default)]
pub struct Watch(Vec<u32>);

impl Watch {
    pub fn start(window: HWND) -> Self {
        let mut watch = Self::default();
        for folder in [
            shell::FOLDERID_StartMenu,
            shell::FOLDERID_CommonStartMenu,
            shell::FOLDERID_AppsFolder,
        ] {
            unsafe {
                let mut pidl = null_mut();
                if shell::SHGetKnownFolderIDList(&folder, 0, null_mut(), &mut pidl) < 0 {
                    continue;
                }
                let entry = shell::SHChangeNotifyEntry {
                    pidl,
                    fRecursive: 1,
                };
                let id = shell::SHChangeNotifyRegister(
                    window,
                    shell::SHCNRF_ShellLevel
                        | shell::SHCNRF_InterruptLevel
                        | shell::SHCNRF_RecursiveInterrupt
                        | shell::SHCNRF_NewDelivery,
                    shell::SHCNE_DISKEVENTS as i32,
                    CHANGED,
                    1,
                    &entry,
                );
                CoTaskMemFree(Some(pidl.cast()));
                if id != 0 {
                    watch.0.push(id);
                }
            }
        }
        watch
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        for id in self.0.drain(..) {
            unsafe {
                shell::SHChangeNotifyDeregister(id);
            }
        }
    }
}

#[derive(Default)]
pub struct Index {
    pub programs: Arc<OnceLock<Vec<Program>>>,
    requests: Option<mpsc::Sender<usize>>,
}

impl Index {
    pub fn start(window: HWND) -> Self {
        let programs = Arc::new(OnceLock::new());
        let shared = Arc::clone(&programs);
        let (tx, rx) = mpsc::channel::<usize>();
        let hwnd = window as isize;
        std::thread::spawn(move || unsafe {
            let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let result = enumerate();
            let success = result.is_ok();
            let list = shared.get_or_init(|| result.unwrap_or_default());
            PostMessageW(hwnd as HWND, READY, success as usize, 0);
            for i in rx {
                if let Some(p) = list.get(i)
                    && p.icon.get().is_none()
                {
                    let _ = p.icon.set(Icon(icon(p) as isize));
                    PostMessageW(hwnd as HWND, ICON_READY, i, 0);
                }
            }
            if initialized {
                CoUninitialize();
            }
        });
        Self {
            programs,
            requests: Some(tx),
        }
    }

    pub fn list(&self) -> &[Program] {
        self.programs.get().map_or(&[], Vec::as_slice)
    }

    pub fn icon(&self, i: usize) -> HICON {
        if let Some(icon) = self.list()[i].icon.get() {
            return icon.0 as HICON;
        }
        if let Some(tx) = &self.requests {
            let _ = tx.send(i);
        }
        null_mut()
    }
}

fn enumerate() -> Result<Vec<Program>> {
    unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        let mut programs = Vec::new();
        loop {
            let mut entry = [None];
            items.Next(&mut entry, None)?;
            let Some(item) = entry[0].take() else { break };
            let Ok(display) = item.GetDisplayName(SIGDN_NORMALDISPLAY) else {
                continue;
            };
            let name = display.to_string();
            CoTaskMemFree(Some(display.0.cast()));
            let Ok(name) = name else { continue };
            if name.trim().is_empty() {
                continue;
            }
            let Ok(raw) = SHGetIDListFromObject(&item) else {
                continue;
            };
            let len = ILGetSize(Some(raw)) as usize;
            if len > 2 {
                let id = std::slice::from_raw_parts(raw.cast::<u8>(), len).to_vec();
                programs.push(Program {
                    name,
                    id,
                    ..Default::default()
                });
            }
            CoTaskMemFree(Some(raw.cast()));
        }
        programs.sort_by_cached_key(|p| p.name.to_lowercase());
        Ok(programs)
    }
}

fn icon(program: &Program) -> HICON {
    unsafe {
        let mut info = shell::SHFILEINFOW::default();
        shell::SHGetFileInfoW(
            program.id.as_ptr().cast(),
            0,
            &mut info,
            size_of::<shell::SHFILEINFOW>() as u32,
            shell::SHGFI_PIDL | shell::SHGFI_ICON | shell::SHGFI_LARGEICON,
        );
        info.hIcon
    }
}

pub fn open(mut id: Vec<u8>) -> bool {
    // No part of the search string is passed to a command interpreter.
    unsafe {
        let mut info = shell::SHELLEXECUTEINFOW {
            cbSize: size_of::<shell::SHELLEXECUTEINFOW>() as u32,
            fMask: shell::SEE_MASK_INVOKEIDLIST
                | shell::SEE_MASK_FLAG_NO_UI
                | shell::SEE_MASK_NOASYNC,
            lpIDList: id.as_mut_ptr().cast(),
            nShow: SW_SHOWNORMAL,
            ..Default::default()
        };
        !id.is_empty() && shell::ShellExecuteExW(&mut info) != 0
    }
}

pub fn open_uri(uri: &str) -> bool {
    let wide: Vec<_> = uri.encode_utf16().chain([0]).collect();
    unsafe {
        shell::ShellExecuteW(
            null_mut(),
            null(),
            wide.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize
            > 32
    }
}

pub fn chord(modifier: u16, key: u16) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
    unsafe {
        if [VK_CONTROL, VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN]
            .iter()
            .any(|&vk| GetAsyncKeyState(vk as i32) < 0)
        {
            return false;
        }
        let keys = [
            (modifier, 0),
            (key, 0),
            (key, KEYEVENTF_KEYUP),
            (modifier, KEYEVENTF_KEYUP),
        ]
        .map(|(vk, flags)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        });
        SendInput(keys.len() as u32, keys.as_ptr(), size_of::<INPUT>() as i32) == keys.len() as u32
    }
}

pub fn copy(window: HWND, value: &str) -> bool {
    use windows_sys::Win32::System::{DataExchange::*, Memory::*};
    let wide: Vec<_> = value.encode_utf16().chain([0]).collect();
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, size_of_val(wide.as_slice()));
        if mem.is_null() {
            return false;
        }
        let ptr = GlobalLock(mem);
        if ptr.is_null() {
            GlobalFree(mem);
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast(), wide.len());
        GlobalUnlock(mem);
        let mut copied = false;
        if OpenClipboard(window) != 0 {
            const CF_UNICODETEXT: u32 = 13;
            copied = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, mem).is_null();
            CloseClipboard();
        }
        if !copied {
            GlobalFree(mem);
        }
        copied
    }
}
