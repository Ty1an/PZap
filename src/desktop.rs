use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Layout {
    Left,
    Right,
    Center,
    Maximize,
    Restore,
}

#[derive(Default, Clone, Copy)]
pub struct Target {
    window: HWND,
    thread: u32,
}

impl Target {
    pub fn current() -> Self {
        unsafe {
            let window = GetForegroundWindow();
            Self {
                window,
                thread: GetWindowThreadProcessId(window, null_mut()),
            }
        }
    }

    fn valid(self) -> bool {
        unsafe {
            self.thread != 0
                && IsWindowVisible(self.window) != 0
                && self.window != GetShellWindow()
                && GetWindowThreadProcessId(self.window, null_mut()) == self.thread
        }
    }

    pub fn paste(self) -> bool {
        unsafe {
            if !self.valid() {
                return false;
            }
            SetForegroundWindow(self.window);
            GetForegroundWindow() == self.window && apps::chord(VK_CONTROL, VK_V)
        }
    }

    pub fn arrange(self, layout: Layout) -> bool {
        if !self.valid() {
            return false;
        }
        let window = self.window;
        unsafe {
            if matches!(layout, Layout::Maximize | Layout::Restore) {
                return ShowWindowAsync(
                    window,
                    if layout == Layout::Maximize {
                        SW_MAXIMIZE
                    } else {
                        SW_RESTORE
                    },
                ) != 0;
            }
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let mut rect = RECT::default();
            if GetMonitorInfoW(
                MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
                &mut info,
            ) == 0
                || GetWindowRect(window, &mut rect) == 0
            {
                return false;
            }
            let area = info.rcWork;
            let w = area.right - area.left;
            let h = area.bottom - area.top;
            let (x, y, width, height) = match layout {
                Layout::Left => (0, 0, w / 2, h),
                Layout::Right => (w / 2, 0, w - w / 2, h),
                _ => {
                    let width = (rect.right - rect.left).min(w);
                    let height = (rect.bottom - rect.top).min(h);
                    ((w - width) / 2, (h - height) / 2, width, height)
                }
            };
            if IsZoomed(window) != 0 {
                ShowWindowAsync(window, SW_RESTORE);
            }
            SetWindowPos(
                window,
                null_mut(),
                area.left + x,
                area.top + y,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            ) != 0
        }
    }
}

impl App {
    pub fn notify(&self, message: &str) {
        let mut data = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window,
            uID: 1,
            uFlags: NIF_INFO,
            ..Default::default()
        };
        for (dest, c) in data.szInfoTitle.iter_mut().zip("PZap".encode_utf16()) {
            *dest = c;
        }
        for (dest, c) in data.szInfo.iter_mut().zip(message.encode_utf16()) {
            *dest = c;
        }
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &data);
        }
    }

    pub fn insert(&self, copied: bool) {
        if !copied {
            self.status.set("Clipboard unavailable");
            self.invalidate_panel(FOOT, HEIGHT);
            return;
        }
        let copy_only = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
        self.hide();
        if !copy_only && !self.previous.get().paste() {
            self.notify("Copied. Press Ctrl+V in the destination app to paste.");
        }
    }

    pub fn focus(&self, minutes: u32) {
        self.hide();
        unsafe {
            KillTimer(self.window, 3);
            if minutes == 0 {
                self.notify("Focus timer stopped.");
            } else if SetTimer(self.window, 3, minutes * 60_000, None) != 0 {
                self.notify(&format!("Focus timer started for {minutes} min."));
            } else {
                self.notify("Could not start a focus timer.");
            }
        }
    }
}
