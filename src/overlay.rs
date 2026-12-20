//! Placement and z-order for a normal desktop popup over borderless windows.
use super::*;

pub const CHECK_TIMER: usize = 9;

#[derive(Default)]
pub struct Overlay {
    fullscreen: Cell<HWND>,
}

fn covers(client: RECT, screen: RECT) -> bool {
    client.left <= screen.left
        && client.top <= screen.top
        && client.right >= screen.right
        && client.bottom >= screen.bottom
}

fn fullscreen_display(hwnd: HWND) -> Option<(HMONITOR, RECT)> {
    unsafe {
        if hwnd.is_null()
            || hwnd == GetShellWindow()
            || hwnd == GetDesktopWindow()
            || IsWindowVisible(hwnd) == 0
            || IsIconic(hwnd) != 0
        {
            return None;
        }
        // The client area excludes borders and title bars on maximized windows.
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut rect = RECT::default();
        let mut origin = POINT::default();
        if GetMonitorInfoW(monitor, &mut info) == 0
            || GetClientRect(hwnd, &mut rect) == 0
            || ClientToScreen(hwnd, &mut origin) == 0
        {
            return None;
        }
        OffsetRect(&mut rect, origin.x, origin.y);
        covers(rect, info.rcMonitor).then_some((monitor, info.rcMonitor))
    }
}

fn raise(window: HWND) {
    unsafe {
        SetWindowPos(
            window,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
}

impl Overlay {
    pub fn begin(&self) {
        self.fullscreen.set(unsafe { GetForegroundWindow() });
    }

    pub fn placement(&self) -> (HMONITOR, RECT) {
        if let Some(display) = fullscreen_display(self.fullscreen.get()) {
            return display;
        }
        self.fullscreen.set(null_mut());
        unsafe {
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            GetMonitorInfoW(monitor, &mut info);
            (monitor, info.rcWork)
        }
    }

    pub fn activate(&self, window: HWND, focus: HWND) {
        unsafe {
            SetForegroundWindow(window);
            if IsWindowVisible(window) == 0 {
                return;
            }
            // A hidden window can lose its position in the topmost band during activation.
            raise(window);
            if GetForegroundWindow() == window {
                SetFocus(focus);
            }
            if !self.fullscreen.get().is_null() && IsWindowVisible(window) != 0 {
                SetTimer(window, CHECK_TIMER, 200, None);
            }
        }
    }

    pub fn check(&self, window: HWND, foreground: HWND) {
        unsafe {
            let target = self.fullscreen.get();
            if target.is_null() || IsWindowVisible(window) == 0 || IsWindowVisible(target) == 0 {
                self.stop(window);
                return;
            }
            // Some games reassert TOPMOST without activating. Only correct that
            // specific occlusion; never take focus back from another app.
            if foreground != window && foreground != target {
                return;
            }
            let mut rect = RECT::default();
            if GetWindowRect(window, &mut rect) == 0 {
                return;
            }
            let point = POINT {
                x: (rect.left + rect.right) / 2,
                y: (rect.top + rect.bottom) / 2,
            };
            if GetAncestor(WindowFromPoint(point), GA_ROOT) == target {
                raise(window);
            }
        }
    }

    pub fn stop(&self, window: HWND) {
        self.fullscreen.set(null_mut());
        unsafe {
            KillTimer(window, CHECK_TIMER);
        }
    }
}

#[test]
fn borderless_covers_the_full_display_even_at_negative_coordinates() {
    let screen = RECT {
        left: -1920,
        top: -100,
        right: 0,
        bottom: 980,
    };
    assert!(covers(screen, screen));
    assert!(covers(
        RECT {
            left: -1922,
            right: 2,
            ..screen
        },
        screen
    ));
    assert!(!covers(
        RECT {
            bottom: 940,
            ..screen
        },
        screen
    ));
    assert!(!covers(RECT { top: -68, ..screen }, screen));
}

#[test]
#[ignore = "requires an interactive desktop for two nonactivating test windows"]
fn recovers_above_a_borderless_topmost_window() {
    unsafe {
        let class = w!("BorderlessPlacement.Test");
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(DefWindowProcW),
            hInstance: instance,
            lpszClassName: class,
            ..Default::default()
        };
        assert_ne!(RegisterClassW(&wc), 0);
        let (monitor, _) = Overlay::default().placement();
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert_ne!(GetMonitorInfoW(monitor, &mut info), 0);
        let screen = info.rcMonitor;
        let mid = POINT {
            x: (screen.left + screen.right) / 2,
            y: (screen.top + screen.bottom) / 2,
        };
        let create = |x, y, w, h| {
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
                class,
                w!("Overlay test"),
                WS_POPUP,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                instance,
                null(),
            );
            assert!(!hwnd.is_null());
            SetLayeredWindowAttributes(hwnd, 0, 1, LWA_ALPHA);
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                w,
                h,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
            hwnd
        };
        let back = create(
            screen.left,
            screen.top,
            screen.right - screen.left,
            screen.bottom - screen.top,
        );
        let popup = create(mid.x - 160, mid.y - 90, 320, 180);
        let overlay = Overlay::default();
        overlay.fullscreen.set(back);
        let (_, area) = overlay.placement();
        assert_eq!(overlay.fullscreen.get(), back);
        assert_eq!(
            (area.left, area.top, area.right, area.bottom),
            (screen.left, screen.top, screen.right, screen.bottom)
        );
        assert_eq!(WindowFromPoint(mid), popup);
        raise(back);
        assert_eq!(WindowFromPoint(mid), back);
        overlay.check(popup, null_mut());
        assert_eq!(WindowFromPoint(mid), back);
        overlay.check(popup, popup);
        assert_eq!(WindowFromPoint(mid), popup);
        overlay.stop(popup);
        raise(back);
        overlay.check(popup, popup);
        assert_eq!(WindowFromPoint(mid), back);
        DestroyWindow(popup);
        DestroyWindow(back);
        UnregisterClassW(class, instance);
    }
}
