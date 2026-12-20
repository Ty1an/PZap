use super::*;
use windows_sys::{Win32::System::Registry::*, core::PCWSTR};

const SETTINGS: PCWSTR = w!("Software\\PZap");
const VALUE: PCWSTR = w!("Shortcut");
const FIELD: i32 = 100;
// The native hotkey control packs a virtual key and HOTKEYF_* flags into a WORD.
const DEFAULT: u32 = VK_K as u32 | ((HOTKEYF_CONTROL | HOTKEYF_ALT) << 8);
const CTRL_SPACE: u32 = VK_SPACE as u32 | (HOTKEYF_CONTROL << 8);

fn modifiers(keys: u32) -> Option<u32> {
    let vk = (keys & 255) as u16;
    let flags = keys >> 8;
    if vk == 0 || vk == VK_F12 || flags > 15 {
        return None;
    }
    let mut mods = 0;
    if flags & HOTKEYF_CONTROL != 0 {
        mods |= MOD_CONTROL;
    }
    if flags & HOTKEYF_ALT != 0 {
        mods |= MOD_ALT;
    }
    if flags & HOTKEYF_SHIFT != 0 {
        mods |= MOD_SHIFT;
    }
    (mods != 0 || (VK_F1..=VK_F24).contains(&vk)).then_some(mods)
}

fn register(window: HWND, keys: u32) -> bool {
    modifiers(keys).is_some_and(|mods| unsafe {
        RegisterHotKey(window, keys as i32, mods | MOD_NOREPEAT, keys & 255) != 0
    })
}

pub fn register_saved(window: HWND) -> Option<u32> {
    let mut saved = 0u32;
    let mut size = 4;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            SETTINGS,
            VALUE,
            RRF_RT_REG_DWORD,
            null_mut(),
            (&raw mut saved).cast(),
            &mut size,
        )
    };
    if result != ERROR_SUCCESS || modifiers(saved).is_none() {
        saved = DEFAULT;
    }
    register(window, saved).then_some(saved)
}

pub fn label(keys: u32) -> String {
    let Some(mods) = modifiers(keys) else {
        return "No shortcut".into();
    };
    let mut label = String::new();
    for (flag, name) in [
        (MOD_CONTROL, "Ctrl+"),
        (MOD_ALT, "Alt+"),
        (MOD_SHIFT, "Shift+"),
    ] {
        if mods & flag != 0 {
            label.push_str(name);
        }
    }
    let mut name = [0; 64];
    unsafe {
        let scan = MapVirtualKeyW(keys & 255, MAPVK_VK_TO_VSC);
        let ext = (keys >> 8) & HOTKEYF_EXT != 0;
        let len = GetKeyNameTextW(
            ((scan << 16) | ((ext as u32) << 24)) as i32,
            name.as_mut_ptr(),
            name.len() as i32,
        );
        label.push_str(&String::from_utf16_lossy(&name[..len as usize]));
    }
    label
}

fn apply(app: &App, keys: u32) -> Result<(), PCWSTR> {
    let old = app.shortcut.get();
    if modifiers(keys).is_none() {
        return Err(w!(
            "Use Ctrl, Alt or Shift with a key, or a function key other than F12."
        ));
    }
    if old == keys {
        return Ok(());
    }
    // Reserve the new chord first, so a conflict or failed save leaves the original active.
    if !register(app.window, keys) {
        return Err(w!("This shortcut is unavailable. Try another combination."));
    }
    unsafe {
        if RegSetKeyValueW(
            HKEY_CURRENT_USER,
            SETTINGS,
            VALUE,
            REG_DWORD,
            (&raw const keys).cast(),
            4,
        ) != ERROR_SUCCESS
        {
            UnregisterHotKey(app.window, keys as i32);
            return Err(w!(
                "Could not save the shortcut. Your previous shortcut is unchanged."
            ));
        }
        if old != 0 {
            UnregisterHotKey(app.window, old as i32);
        }
    }
    app.shortcut.set(keys);
    app.tray(NIM_MODIFY);
    Ok(())
}

pub fn change(app: &App) {
    unsafe {
        let init = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_HOTKEY_CLASS,
        };
        if InitCommonControlsEx(&init) == 0
            || DialogBoxParamW(
                GetModuleHandleW(null()),
                2 as _,
                app.window,
                Some(dialog),
                app as *const App as isize,
            ) == -1
        {
            MessageBoxW(
                app.window,
                w!("Could not open the shortcut editor."),
                w!("PZap"),
                MB_ICONERROR,
            );
        }
    }
}

unsafe extern "system" fn dialog(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    unsafe {
        match msg {
            WM_INITDIALOG => {
                // The modal dialog closes before change() returns.
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, lp);
                let keys = (*(lp as *const App)).shortcut.get();
                let initial = if keys == 0 { DEFAULT } else { keys };
                SendDlgItemMessageW(hwnd, FIELD, HKM_SETHOTKEY, initial as usize, 0);
            }
            WM_COMMAND => match (wp & 0xffff) as i32 {
                IDOK => {
                    let app = &*(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const App);
                    let keys = SendDlgItemMessageW(hwnd, FIELD, HKM_GETHOTKEY, 0, 0) as u32;
                    match apply(app, keys) {
                        Ok(()) => {
                            EndDialog(hwnd, 1);
                        }
                        Err(error) => {
                            MessageBoxW(hwnd, error, w!("PZap"), MB_ICONWARNING);
                            SetFocus(GetDlgItem(hwnd, FIELD));
                        }
                    }
                }
                101 | 102 => {
                    let keys = if wp & 0xffff == 102 {
                        CTRL_SPACE
                    } else {
                        DEFAULT
                    };
                    SendDlgItemMessageW(hwnd, FIELD, HKM_SETHOTKEY, keys as usize, 0);
                    SetFocus(GetDlgItem(hwnd, FIELD));
                }
                IDCANCEL => {
                    EndDialog(hwnd, 0);
                }
                _ => return 0,
            },
            _ => return 0,
        }
        1
    }
}

#[test]
fn shortcut_flags_and_invalid_keys() {
    assert_eq!(modifiers(DEFAULT), Some(MOD_ALT | MOD_CONTROL));
    assert_eq!(modifiers(CTRL_SPACE), Some(MOD_CONTROL));
    assert_eq!(modifiers(VK_A as u32 | HOTKEYF_SHIFT << 8), Some(MOD_SHIFT));
    assert_eq!(modifiers(VK_F8 as u32), Some(0));
    assert_eq!(modifiers(VK_F12 as u32), None);
    assert_eq!(modifiers(VK_A as u32), None);
    assert_eq!(modifiers(0), None);
}

fn parse_chord(name: &str) -> Option<u32> {
    let mut parts = name.split('+').map(str::trim);
    let main = parts.next_back()?.to_ascii_uppercase();
    let key = match main.as_bytes() {
        [ch] if ch.is_ascii_alphanumeric() => *ch as u32,
        b"SPACE" => VK_SPACE as u32,
        _ => return None,
    };
    let mut flags = 0;
    for part in parts {
        flags |= match part.to_ascii_lowercase().as_str() {
            "ctrl" => HOTKEYF_CONTROL,
            "alt" => HOTKEYF_ALT,
            "shift" => HOTKEYF_SHIFT,
            _ => return None,
        };
    }
    (flags & (HOTKEYF_CONTROL | HOTKEYF_ALT) != 0).then_some(key | flags << 8)
}

impl App {
    pub fn reload_shortcuts(&self) {
        let entries = library::load();
        if entries == self.launcher.borrow().library {
            return;
        }
        let mut hotkeys = self.hotkeys.borrow_mut();
        for (id, _) in hotkeys.drain(..) {
            unsafe {
                UnregisterHotKey(self.window, id as i32);
            }
        }
        for item in entries.iter().filter(|e| e.kind == library::Kind::Hotkey) {
            if let Some(id) = parse_chord(&item.name)
                && id != self.shortcut.get()
                && !hotkeys.iter().any(|(key, _)| *key == id)
                && register(self.window, id)
            {
                hotkeys.push((id, item.value.clone()));
            } else {
                self.notify("A hotkey in shortcuts.txt is invalid or already in use.");
            }
        }
        self.launcher.borrow_mut().library = entries;
    }

    pub fn run_shortcut(&self, id: u32) {
        let query = self
            .hotkeys
            .borrow()
            .iter()
            .find(|(key, _)| *key == id)
            .map(|(_, query)| query.clone());
        let Some(query) = query else { return };
        self.show();
        if self.mode.get() != Mode::Home {
            self.switch(Mode::Home);
        }
        self.set_query(&query);
        let launch = self.launcher.borrow().hits.first().is_some_and(|hit| {
            hit.title.eq_ignore_ascii_case(&query)
                && matches!(
                    hit.action,
                    Action::Open(_)
                        | Action::Volume
                        | Action::FileSearch
                        | Action::Calendar
                        | Action::Zap
                        | Action::System(_)
                        | Action::Browse(_)
                        | Action::Notes
                        | Action::Arrange(_)
                )
        });
        if launch {
            self.activate();
        }
    }
}

#[test]
fn chord_syntax() {
    assert_eq!(parse_chord("ctrl + Space"), Some(CTRL_SPACE));
    assert_eq!(parse_chord("Ctrl+Alt+K"), Some(DEFAULT));
    assert_eq!(parse_chord("Shift+A"), None);
    assert_eq!(parse_chord("K"), None);
}
