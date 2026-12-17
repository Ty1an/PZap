#![windows_subsystem = "windows"]

mod process;
mod shortcut;
mod view;

use process::{Id, Processes};
use std::{
    cell::{Cell, RefCell},
    ptr::{null, null_mut},
};
use view::*;
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::*, HiDpi::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::w,
};

const TRAY: u32 = WM_APP + 1;
const OPEN: u32 = WM_APP + 2;

#[derive(Default)]
struct App {
    window: HWND,
    edit: HWND,
    list: HWND,
    data: RefCell<Processes>,
    view: RefCell<View>,
    status: Cell<&'static str>,
    live_sort: Cell<bool>,
    shortcut: Cell<u32>,
    taskbar_created: u32,
}

impl App {
    fn show(&self) {
        unsafe {
            if IsWindowVisible(self.window) != 0 {
                SetForegroundWindow(self.window);
                SetFocus(self.edit);
                return;
            }
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info);
            let area = info.rcWork;
            let (mut dx, mut dy) = (96, 96);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            let (width, height) = (scaled(WIDTH, dx as i32), scaled(HEIGHT, dy as i32));
            SetWindowPos(
                self.window,
                HWND_TOPMOST,
                (area.left + area.right - width) / 2,
                (area.top + area.bottom - height) / 2,
                width,
                height,
                SWP_NOACTIVATE,
            );
            self.view.borrow_mut().layout(self, dx as i32);
            SetWindowTextW(self.edit, w!(""));
            self.live_sort.set(true);
            self.status.set("");
            self.update(true, true);
            ShowWindow(self.window, SW_SHOW);
            SetForegroundWindow(self.window);
            SetFocus(self.edit);
            SetTimer(self.window, 1, 250, None);
        }
    }

    fn hide(&self) {
        unsafe {
            KillTimer(self.window, 1);
            ShowWindow(self.window, SW_HIDE);
        }
        *self.data.borrow_mut() = Processes::default();
        unsafe {
            SendMessageW(self.edit, WM_SETFONT, 0, 0);
        }
        *self.view.borrow_mut() = View::default();
    }

    fn selected(&self) -> Option<Id> {
        let index = unsafe { SendMessageW(self.list, LB_GETCURSEL, 0, 0) };
        self.data.borrow().matches.get(index as usize).copied()
    }

    fn update(&self, sample: bool, reset: bool) {
        unsafe {
            let old = self.selected();
            let mut text = [0; 257];
            let len = GetWindowTextW(self.edit, text.as_mut_ptr(), text.len() as i32);
            let query = String::from_utf16_lossy(&text[..len as usize]);
            if !sample {
                self.live_sort.set(query.trim().is_empty());
            }
            let mut data = self.data.borrow_mut();
            if sample && let Err(error) = data.refresh() {
                self.status.set(error);
                InvalidateRect(self.window, null(), 0);
                return;
            }
            let before = data.matches.clone();
            let initial = data.filter(&query, reset);
            let changed = before != data.matches;
            let current = if reset { initial } else { old };
            let index = current.and_then(|id| data.matches.iter().position(|&p| p == id));
            if !reset && old.is_some() && index.is_none() {
                self.status.set("Process exited. Select another.");
            }
            drop(data);
            if changed || reset {
                let top = SendMessageW(self.list, LB_GETTOPINDEX, 0, 0);
                SendMessageW(self.list, WM_SETREDRAW, 0, 0);
                SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
                let data = self.data.borrow();
                for id in &data.matches {
                    let label = format!("{}, PID {}\0", data.all[id].name, id.pid);
                    let wide: Vec<_> = label.encode_utf16().collect();
                    SendMessageW(self.list, LB_ADDSTRING, 0, wide.as_ptr() as isize);
                }
                SendMessageW(self.list, LB_SETCURSEL, index.unwrap_or(usize::MAX), 0);
                if !reset {
                    let top = index.map_or(top as usize, |i| i.min(top as usize));
                    SendMessageW(self.list, LB_SETTOPINDEX, top, 0);
                }
                SendMessageW(self.list, WM_SETREDRAW, 1, 0);
                ShowWindow(
                    self.list,
                    if data.matches.is_empty() {
                        SW_HIDE
                    } else {
                        SW_SHOWNA
                    },
                );
            }
            InvalidateRect(self.list, null(), 1);
            InvalidateRect(self.window, null(), 0);
        }
    }

    fn end(&self) {
        if let Some(id) = self.selected() {
            let index = unsafe { SendMessageW(self.list, LB_GETCURSEL, 0, 0) };
            let top = unsafe { SendMessageW(self.list, LB_GETTOPINDEX, 0, 0) };
            if !(top..top + COUNT as isize).contains(&index) {
                return;
            }
            match id.end() {
                Ok(()) => self.hide(),
                Err(error) => {
                    self.status.set(error);
                    unsafe {
                        InvalidateRect(self.window, null(), 0);
                    }
                }
            }
        }
    }

    fn key(&self, key: u16, repeat: bool) -> bool {
        unsafe {
            match key {
                VK_ESCAPE => self.hide(),
                VK_RETURN => {
                    if !repeat {
                        self.end();
                    }
                }
                VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT => {
                    self.live_sort.set(false);
                    self.status.set("");
                    let count = self.data.borrow().matches.len() as isize;
                    if count > 0 {
                        let i = SendMessageW(self.list, LB_GETCURSEL, 0, 0);
                        let step = match key {
                            VK_UP => -1,
                            VK_DOWN => 1,
                            VK_PRIOR => -COUNT,
                            _ => COUNT,
                        };
                        let top = SendMessageW(self.list, LB_GETTOPINDEX, 0, 0);
                        let next = if i < 0 {
                            top
                        } else {
                            (i + step as isize).clamp(0, count - 1)
                        };
                        SendMessageW(self.list, LB_SETCURSEL, next as usize, 0);
                    }
                    InvalidateRect(self.window, null(), 0);
                }
                VK_A if GetKeyState(VK_CONTROL as i32) < 0 => {
                    SendMessageW(self.edit, EM_SETSEL, 0, -1);
                }
                _ => return false,
            }
        }
        true
    }

    fn tray(&self, op: u32) {
        unsafe {
            let mut data = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.window,
                uID: 1,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
                uCallbackMessage: TRAY,
                hIcon: LoadIconW(GetModuleHandleW(null()), 1 as _),
                ..Default::default()
            };
            for (out, ch) in data
                .szTip
                .iter_mut()
                .zip(format!("PZap  •  {}", shortcut::label(self.shortcut.get())).encode_utf16())
            {
                *out = ch;
            }
            Shell_NotifyIconW(op, &data);
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        // main owns the app for the entire message loop. Windows can re-enter this
        // callback while dispatching control messages, so only share an &App.
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const App;
        let Some(app) = ptr.as_ref() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            OPEN | WM_HOTKEY | TRAY if IsWindowEnabled(hwnd) == 0 => return 0,
            OPEN => app.show(),
            WM_HOTKEY if wp as u32 == app.shortcut.get() => {
                if IsWindowVisible(hwnd) != 0 {
                    app.hide()
                } else {
                    app.show()
                }
            }
            WM_ACTIVATE if wp as u16 == WA_INACTIVE as u16 && IsWindowVisible(hwnd) != 0 => {
                app.hide()
            }
            WM_SETFOCUS => {
                SetFocus(app.edit);
            }
            WM_TIMER if IsWindowVisible(hwnd) != 0 => {
                SetTimer(hwnd, 1, 1000, None);
                app.update(true, app.live_sort.get());
            }
            WM_COMMAND => match (lp as HWND, (wp >> 16) as u32) {
                (h, EN_CHANGE) if h == app.edit && IsWindowVisible(hwnd) != 0 => {
                    app.status.set("");
                    InvalidateRect(app.edit, null(), 1);
                    app.update(false, true);
                }
                (h, LBN_SELCHANGE) if h == app.list => {
                    app.live_sort.set(false);
                    app.status.set("");
                    SetFocus(app.edit);
                    InvalidateRect(hwnd, null(), 0);
                }
                _ => {}
            },
            WM_LBUTTONUP => {
                let (x, y) = ((lp as u16) as i32, (lp >> 16) as i32);
                let px = |v| app.view.borrow().px(v);
                if x >= px(612) && y < px(58) {
                    app.hide();
                } else if x >= px(488) && y >= px(FOOT) {
                    app.end();
                }
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let dc = wp as HDC;
                SetTextColor(dc, TEXT);
                SetBkColor(dc, 0);
                return GetStockObject(BLACK_BRUSH) as isize;
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut paint);
                app.view.borrow().panel(
                    dc,
                    &app.data.borrow(),
                    app.status.get(),
                    app.selected().is_some(),
                    app.live_sort.get(),
                );
                EndPaint(hwnd, &paint);
            }
            WM_DRAWITEM => {
                app.view
                    .borrow_mut()
                    .row(&*(lp as *const DRAWITEMSTRUCT), &app.data.borrow());
                return 1;
            }
            TRAY if lp as u32 == WM_LBUTTONUP => app.show(),
            TRAY if lp as u32 == WM_RBUTTONUP => {
                let menu = CreatePopupMenu();
                let open: Vec<_> = format!("Open PZap\t{}\0", shortcut::label(app.shortcut.get()))
                    .encode_utf16()
                    .collect();
                AppendMenuW(menu, MF_STRING, 1, open.as_ptr());
                AppendMenuW(menu, MF_STRING, 3, w!("Change shortcut..."));
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
                AppendMenuW(menu, MF_STRING, 2, w!("Quit PZap"));
                let mut pt = POINT::default();
                GetCursorPos(&mut pt);
                SetForegroundWindow(hwnd);
                let action = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    null(),
                );
                DestroyMenu(menu);
                match action {
                    1 => app.show(),
                    3 => shortcut::change(app),
                    2 => {
                        DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
            WM_DESTROY => {
                app.tray(NIM_DELETE);
                UnregisterHotKey(hwnd, app.shortcut.get() as i32);
                PostQuitMessage(0);
            }
            _ if msg == app.taskbar_created => app.tray(NIM_ADD),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        0
    }
}

fn main() {
    unsafe {
        let instance = GetModuleHandleW(null());
        let class = w!("PZap.Picker");
        let existing = FindWindowW(class, null());
        if !existing.is_null() {
            SetForegroundWindow(existing);
            PostMessageW(existing, OPEN, 0, 0);
            return;
        }
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: class,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hIcon: LoadIconW(instance, 1 as _),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_COMPOSITED,
            class,
            w!("PZap"),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            WIDTH,
            HEIGHT,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        let child = |kind, style| {
            CreateWindowExW(
                0,
                kind,
                null(),
                WS_CHILD | WS_VISIBLE | style,
                0,
                0,
                0,
                0,
                window,
                null_mut(),
                instance,
                null(),
            )
        };
        let edit = child(w!("EDIT"), ES_AUTOHSCROLL as u32);
        let list = child(
            w!("LISTBOX"),
            (LBS_OWNERDRAWFIXED | LBS_HASSTRINGS | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32,
        );
        if window.is_null() || edit.is_null() || list.is_null() {
            MessageBoxW(
                null_mut(),
                w!("Could not create the process picker."),
                w!("PZap"),
                MB_ICONERROR,
            );
            return;
        }
        let app = App {
            window,
            edit,
            list,
            taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
            ..Default::default()
        };
        SetWindowLongPtrW(window, GWLP_USERDATA, (&raw const app) as isize);
        for (attribute, value) in [
            (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND),
            (DWMWA_BORDER_COLOR, 0x383838),
        ] {
            DwmSetWindowAttribute(window, attribute as u32, (&raw const value).cast(), 4);
        }
        SendMessageW(edit, EM_SETLIMITTEXT, 256, 0);
        SetWindowSubclass(edit, Some(search_hint), 1, 0);
        if let Some(keys) = shortcut::register_saved(window) {
            app.shortcut.set(keys);
        } else {
            MessageBoxW(
                window,
                w!(
                    "The shortcut is unavailable. Right-click PZap in the system tray to change it."
                ),
                w!("PZap"),
                MB_ICONWARNING,
            );
        }
        app.tray(NIM_ADD);
        if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new("--tray")) {
            app.show();
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_MOUSEWHEEL {
                app.live_sort.set(false);
                let delta = (msg.wParam >> 16) as i16;
                let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0);
                let last = (app.data.borrow().matches.len() as isize - COUNT as isize).max(0);
                let next = (top - 3 * delta.signum() as isize).clamp(0, last);
                SendMessageW(list, LB_SETTOPINDEX, next as usize, 0);
                let i = SendMessageW(list, LB_GETCURSEL, 0, 0);
                if i < next || i >= next + COUNT as isize {
                    SendMessageW(list, LB_SETCURSEL, usize::MAX, 0);
                    InvalidateRect(window, null(), 0);
                }
                continue;
            }
            if msg.hwnd == list && msg.message == WM_LBUTTONDOWN {
                app.live_sort.set(false);
            }
            if msg.message == WM_KEYDOWN
                && (msg.hwnd == edit || msg.hwnd == list)
                && app.key(msg.wParam as u16, msg.lParam & (1 << 30) != 0)
            {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
