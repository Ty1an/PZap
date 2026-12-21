#![windows_subsystem = "windows"]

mod apps;
mod backdrop;
mod clipboard;
mod desktop;
mod files;
mod fonts;
mod launcher;
mod library;
mod mixer;
mod overlay;
mod process;
mod shortcut;
mod startup;
mod view;

use chrono::{Datelike, Days, NaiveDate};
use launcher::{Action, Launcher};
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

#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum Mode {
    #[default]
    Home,
    Files,
    Zap,
    Calendar(NaiveDate),
    Volume,
}

#[derive(Default)]
struct App {
    window: HWND,
    overlay: overlay::Overlay,
    edit: HWND,
    list: HWND,
    data: RefCell<Processes>,
    browser: RefCell<Option<files::Browser>>,
    mixer: RefCell<mixer::Mixer>,
    launcher: RefCell<Launcher>,
    pending_index: RefCell<Option<apps::Index>>,
    last_scan: Cell<Option<std::time::Instant>>,
    mode: Cell<Mode>,
    changing: Cell<bool>,
    view: RefCell<View>,
    fonts: fonts::Fonts,
    status: Cell<&'static str>,
    live_sort: Cell<bool>,
    previous: Cell<desktop::Target>,
    hotkeys: RefCell<Vec<(u32, String)>>,
    shortcut: Cell<u32>,
    taskbar_created: u32,
}

impl App {
    fn scan_apps(&self) {
        let mut pending = self.pending_index.borrow_mut();
        if pending.is_none() {
            *pending = Some(apps::Index::start(self.window));
        } else {
            // A second installer change may have arrived mid-scan.
            self.schedule_scan();
        }
    }

    fn schedule_scan(&self) {
        // Restart one timer for the whole burst of installer notifications.
        unsafe {
            SetTimer(self.window, apps::RESCAN_TIMER, 1500, None);
        }
    }

    fn apps_ready(&self, success: bool) {
        let Some(next) = self.pending_index.take() else {
            return;
        };
        let mut home = self.launcher.borrow_mut();
        if success {
            self.last_scan.set(Some(std::time::Instant::now()));
        } else if home.index.programs.get().is_some() {
            // A transient Shell failure should not empty the launcher.
            return;
        }
        if self.mode.get() != Mode::Home || unsafe { IsWindowVisible(self.window) } == 0 {
            home.index = next;
            return;
        }
        let selected = home.refresh_index(next, &self.query_text(), self.selection());
        let count = home.hits.len();
        drop(home);
        self.populate(count, selected, false);
        unsafe {
            InvalidateRect(self.list, null(), 1);
            InvalidateRect(self.window, null(), 0);
        }
    }

    fn show(&self) {
        unsafe {
            if IsWindowVisible(self.window) != 0 {
                let focus = if matches!(self.mode.get(), Mode::Home | Mode::Zap | Mode::Files) {
                    self.edit
                } else {
                    self.window
                };
                self.overlay.activate(self.window, focus);
                return;
            }
            self.previous.set(desktop::Target::current());
            // Recover missed events without polling in the tray.
            if self.pending_index.borrow().is_none()
                && self
                    .last_scan
                    .get()
                    .is_none_or(|t| t.elapsed().as_secs() >= 60)
            {
                self.scan_apps();
            }
            self.overlay.begin();
            let (monitor, area) = self.overlay.placement();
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
            self.reload_shortcuts();
            self.switch(Mode::Home);
            self.view.borrow().present(self);
            ShowWindow(self.window, SW_SHOW);
            self.paint_controls();
            self.overlay.activate(self.window, self.edit);
        }
    }

    // A layered child gets its own backing store. Prime both surfaces as soon
    // as the parent is visible, even if the query has not changed.
    fn paint_controls(&self) {
        unsafe {
            for hwnd in [self.edit, self.list] {
                InvalidateRect(hwnd, null(), 1);
                UpdateWindow(hwnd);
            }
        }
    }

    fn hide(&self) {
        self.overlay.stop(self.window);
        unsafe {
            KillTimer(self.window, 1);
            KillTimer(self.window, 2);
            ShowWindow(self.window, SW_HIDE);
        }
        *self.data.borrow_mut() = Processes::default();
        unsafe {
            SetWindowTextW(self.edit, w!(""));
            SendMessageW(self.edit, WM_SETFONT, 0, 0);
            SendMessageW(self.list, LB_RESETCONTENT, 0, 0);
        }
        *self.mixer.borrow_mut() = mixer::Mixer::default();
        self.browser.borrow_mut().take();
        self.view.borrow_mut().release_panel();
        self.launcher.borrow_mut().clear_results();
        self.mode.set(Mode::Home);
    }

    fn switch(&self, mode: Mode) {
        self.status.set("");
        self.mode.set(mode);
        *self.browser.borrow_mut() =
            (mode == Mode::Files).then(|| files::Browser::new(self.window));
        self.launcher.borrow_mut().clear_results();
        unsafe {
            KillTimer(self.window, 1);
            KillTimer(self.window, 2);
            *self.mixer.borrow_mut() = mixer::Mixer::default();
            if matches!(mode, Mode::Calendar(_) | Mode::Volume) {
                ShowWindow(self.edit, SW_HIDE);
                ShowWindow(self.list, SW_HIDE);
                SetFocus(self.window);
                if mode == Mode::Volume {
                    match mixer::channels() {
                        Ok(rows) => self.mixer.borrow_mut().rows = rows,
                        Err(_) => self.status.set("Could not access Windows audio"),
                    }
                    SetTimer(self.window, 2, 750, None);
                }
                InvalidateRect(self.window, null(), 0);
                return;
            }
            let px = |n| self.view.borrow().px(n);
            let width = if mode == Mode::Files {
                files::DIVIDER
            } else {
                WIDTH
            };
            MoveWindow(self.list, 0, px(TOP), px(width), px(ROW) * COUNT, 0);
            MoveWindow(self.edit, px(64), px(15), px(310), px(24), 0);
            if mode == Mode::Files {
                ShowWindow(self.list, SW_HIDE);
            }
            self.changing.set(true);
            SetWindowTextW(self.edit, w!(""));
            self.changing.set(false);
            ShowWindow(self.edit, SW_SHOWNA);
            if IsWindowVisible(self.window) != 0 {
                SetFocus(self.edit);
            }
            self.live_sort.set(mode == Mode::Zap);
            if mode == Mode::Zap {
                self.update(true, true);
                SetTimer(self.window, 1, 250, None);
            } else {
                *self.data.borrow_mut() = Processes::default();
                self.update(false, true);
            }
            InvalidateRect(self.edit, null(), 1);
            InvalidateRect(self.list, null(), 1);
            InvalidateRect(self.window, null(), 0);
        }
    }

    fn back(&self) {
        if self.mode.get() == Mode::Home {
            self.hide()
        } else {
            self.switch(Mode::Home)
        }
    }

    fn invalidate_panel(&self, top: i32, bottom: i32) {
        self.invalidate_area(0, top, WIDTH, bottom);
    }

    fn invalidate_area(&self, left: i32, top: i32, right: i32, bottom: i32) {
        let view = self.view.borrow();
        let r = RECT {
            left: view.px(left),
            top: view.px(top),
            right: view.px(right),
            bottom: view.px(bottom),
        };
        unsafe {
            InvalidateRect(self.window, &r, 0);
        }
    }

    fn invalidate_row(&self, row: usize, left: i32, right: i32) {
        let view = self.view.borrow();
        let height = view.px(ROW);
        let top = height * row as i32;
        let r = RECT {
            left: view.px(left),
            top,
            right: view.px(right),
            bottom: top + height,
        };
        unsafe {
            InvalidateRect(self.list, &r, 0);
        }
    }

    fn top(&self) -> usize {
        unsafe { SendMessageW(self.list, LB_GETTOPINDEX, 0, 0) as usize }
    }

    fn selection(&self) -> usize {
        unsafe { SendMessageW(self.list, LB_GETCURSEL, 0, 0) as usize }
    }

    fn selected(&self) -> Option<Id> {
        let index = unsafe { SendMessageW(self.list, LB_GETCURSEL, 0, 0) };
        self.data.borrow().matches.get(index as usize).copied()
    }

    fn query_text(&self) -> String {
        let mut text = [0; 257];
        let len = unsafe { GetWindowTextW(self.edit, text.as_mut_ptr(), text.len() as i32) };
        String::from_utf16_lossy(&text[..len as usize])
    }

    fn update(&self, sample: bool, reset: bool) {
        unsafe {
            let query = self.query_text();
            if self.mode.get() == Mode::Files {
                if let Some(browser) = self.browser.borrow_mut().as_mut() {
                    browser.query(query);
                }
                return;
            }
            let top = self.top();
            let selection = self.selection();
            if self.mode.get() == Mode::Home {
                let mut home = self.launcher.borrow_mut();
                let was_empty = home.query.is_empty();
                let old = std::mem::take(&mut home.hits);
                if query
                    .trim_start()
                    .get(.."clipboard ".len())
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("clipboard "))
                    && home.history.is_none()
                {
                    home.history = Some(clipboard::load(self.window));
                }
                home.search(&query);
                drop(home);
                let home = self.launcher.borrow();
                let hits = &home.hits;
                let selected = hits.first().map(|_| 0);
                if old == *hits && selection == selected.unwrap_or(usize::MAX) && top == 0 {
                    return;
                }
                self.populate(hits.len(), selected, true);
                for row in 0..COUNT as usize {
                    if old.get(top + row) != hits.get(row)
                        || (selection == top + row) != (selected == Some(row))
                    {
                        self.invalidate_row(row, 0, WIDTH);
                    }
                }
                if was_empty != home.query.is_empty()
                    || old.first().is_some_and(|h| h.action == Action::Copy)
                        != hits.first().is_some_and(|h| h.action == Action::Copy)
                {
                    self.invalidate_panel(BANNER, TOP);
                }
                if old.get(selection).map(|h| (h.action, h.kind))
                    != hits.first().map(|h| (h.action, h.kind))
                {
                    self.invalidate_panel(FOOT, HEIGHT);
                    self.invalidate_panel(BANNER, TOP);
                }
                return;
            }
            if self.mode.get() != Mode::Zap {
                return;
            }
            let old = self.selected();
            if !sample {
                self.live_sort.set(query.trim().is_empty());
            }
            let mut data = self.data.borrow_mut();
            let metrics = |ps: &Processes, i: usize| {
                let id = *ps.matches.get(i)?;
                let p = &ps.all[&id];
                Some((id, p.cpu.map(|n| (n * 10.0).round() as u32), p.memory))
            };
            let previous: [_; COUNT as usize] = std::array::from_fn(|i| metrics(&data, top + i));
            let total = data.all.len();
            if sample && let Err(error) = data.refresh() {
                self.status.set(error);
                InvalidateRect(self.window, null(), 0);
                return;
            }
            let before = data.matches.len();
            let initial = data.filter(&query, reset);
            let count = data.matches.len();
            let changed = before != count;
            let current = if reset { initial } else { old };
            let index = current.and_then(|id| data.matches.iter().position(|&p| p == id));
            if !reset && old.is_some() && index.is_none() {
                self.status.set("Process exited. Select another.");
            }
            drop(data);
            if changed || reset || index.unwrap_or(usize::MAX) != selection {
                self.populate(count, index, reset);
            }
            let data = self.data.borrow();
            let next_top = self.top();
            for (row, prior) in previous.into_iter().enumerate() {
                let next = metrics(&data, next_top + row);
                if prior.map(|m| m.0) != next.map(|m| m.0)
                    || (selection == top + row) != (index == Some(next_top + row))
                {
                    self.invalidate_row(row, 0, WIDTH);
                } else if prior != next {
                    self.invalidate_row(row, 406, WIDTH);
                }
            }
            if selection != self.selection()
                || changed
                || total != data.all.len()
                || !self.status.get().is_empty()
            {
                self.invalidate_panel(FOOT, HEIGHT);
            }
        }
    }

    fn populate(&self, count: usize, index: Option<usize>, reset: bool) {
        unsafe {
            let empty = count == 0;
            let top = self.top();
            let mut pending = RECT::default();
            let dirty = GetUpdateRect(self.list, &mut pending, 0) != 0;
            SendMessageW(self.list, WM_SETREDRAW, 0, 0);
            // The owner-drawn list reads visible rows directly from the active model.
            if SendMessageW(self.list, LB_GETCOUNT, 0, 0) as usize != count {
                SendMessageW(self.list, LB_SETCOUNT, count, 0);
            }
            SendMessageW(self.list, LB_SETCURSEL, index.unwrap_or(usize::MAX), 0);
            let top = if reset {
                0
            } else {
                index.map_or(top, |i| {
                    top.clamp((i + 1).saturating_sub(COUNT as usize), i)
                })
            };
            SendMessageW(self.list, LB_SETTOPINDEX, top, 0);
            SendMessageW(self.list, WM_SETREDRAW, 1, 0);
            // The listbox invalidates everything on reset. Preserve pending paints
            // and let update() mark just the rows that actually changed.
            ValidateRect(self.list, null());
            if dirty {
                InvalidateRect(self.list, &pending, 0);
            }
            let mut rect = RECT::default();
            GetClientRect(self.list, &mut rect);
            // Keep unused rows on the parent's glass instead of exposing an
            // unpainted portion of the layered list after filtering.
            let height = self.view.borrow().px(ROW) * count.min(COUNT as usize) as i32;
            if height != rect.bottom {
                SetWindowPos(
                    self.list,
                    null_mut(),
                    0,
                    0,
                    rect.right,
                    height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                InvalidateRect(self.list, null(), 1);
                self.invalidate_panel(TOP, FOOT);
            }
            ShowWindow(self.list, if empty { SW_HIDE } else { SW_SHOWNA });
        }
    }

    fn set_query(&self, text: &str) {
        let wide: Vec<_> = text.encode_utf16().chain([0]).collect();
        unsafe {
            SetWindowTextW(self.edit, wide.as_ptr());
            SendMessageW(self.edit, EM_SETSEL, usize::MAX, -1);
        }
    }

    fn copy(&self, text: &str) {
        if apps::copy(self.window, text) {
            self.hide();
        } else {
            self.status.set("Clipboard unavailable");
            unsafe {
                InvalidateRect(self.window, null(), 0);
            }
        }
    }

    fn launch(&self, open: impl FnOnce() -> bool) {
        self.hide();
        if !open() {
            self.show();
            self.status.set("Could not open this item");
            unsafe {
                InvalidateRect(self.window, null(), 0);
            }
        }
    }

    fn activate(&self) {
        if self.mode.get() == Mode::Files {
            self.file_action(1);
            return;
        }
        if let Mode::Calendar(date) = self.mode.get() {
            self.copy(&date.to_string());
            return;
        }
        let index = unsafe { SendMessageW(self.list, LB_GETCURSEL, 0, 0) };
        let top = unsafe { SendMessageW(self.list, LB_GETTOPINDEX, 0, 0) };
        if !(top..top + COUNT as isize).contains(&index) {
            return;
        }
        if self.mode.get() == Mode::Home {
            let idx = index as usize;
            let Some(action) = self.launcher.borrow().hits.get(idx).map(|h| h.action) else {
                return;
            };
            use Action::*;
            match action {
                Zap => self.switch(Mode::Zap),
                Volume => self.switch(Mode::Volume),
                Calendar => self.switch(Mode::Calendar(launcher::today())),
                Refresh => {
                    self.scan_apps();
                    self.switch(Mode::Home);
                }
                Copy => {
                    let text = self.launcher.borrow().hits[idx].title.clone();
                    self.copy(&text);
                }
                Shortcut => {
                    self.hide();
                    shortcut::change(self);
                }
                ResetRanking => {
                    self.hide();
                    unsafe {
                        if MessageBoxW(
                            self.window,
                            w!("Clear all learned app rankings?"),
                            w!("PZap"),
                            MB_YESNO | MB_DEFBUTTON2,
                        ) == IDYES
                        {
                            let mut home = self.launcher.borrow_mut();
                            home.choices = library::Choices::default();
                            let saved = home.choices.save();
                            drop(home);
                            if saved.is_err() {
                                MessageBoxW(
                                    self.window,
                                    w!("Could not clear saved rankings."),
                                    w!("PZap"),
                                    MB_ICONWARNING,
                                );
                            }
                        }
                    }
                }
                Browse(prefix) => self.set_query(prefix),
                Symbol(glyph) => self.insert(apps::copy(self.window, glyph)),
                Clip(i) => {
                    let item = self
                        .launcher
                        .borrow()
                        .history
                        .as_ref()
                        .and_then(|h| h.get())
                        .and_then(|items| items.get(i))
                        .map(|clip| clip.item.clone());
                    self.insert(item.as_ref().is_some_and(clipboard::restore));
                }
                Focus(minutes) => self.focus(minutes),
                Arrange(layout) => self.launch(|| self.previous.get().arrange(layout)),
                Note => {
                    let text = self.launcher.borrow().argument.clone();
                    self.launch(|| library::append_note(&text).is_ok());
                }
                Saved(i) if self.launcher.borrow().library[i].kind == library::Kind::Snippet => {
                    let text = self.launcher.borrow().library[i]
                        .value
                        .replace("{date}", &launcher::today().to_string())
                        .replace("{time}", &launcher::local_time());
                    self.insert(apps::copy(self.window, &text));
                }
                Open(i) => {
                    let home = self.launcher.borrow();
                    let program = &home.index.list()[i];
                    let (id, name, query) =
                        (program.id.clone(), program.name.clone(), home.query.clone());
                    drop(home);
                    self.launch(|| {
                        let opened = apps::open(id);
                        if opened && !query.is_empty() {
                            let mut home = self.launcher.borrow_mut();
                            home.choices.record(&query, &name);
                            let _ = home.choices.save();
                        }
                        opened
                    });
                }
                System(uri) => self.launch(|| apps::open_uri(uri)),
                WindowsKey(key) => self.launch(|| apps::chord(VK_LWIN, key)),
                FileSearch => {
                    let query = self.launcher.borrow().file_query.clone();
                    self.open_files(&query);
                }
                Saved(i) => {
                    let home = self.launcher.borrow();
                    let link = home.library[i].url(&home.argument);
                    drop(home);
                    self.launch(|| apps::open_uri(&link));
                }
                Notes | EditLibrary => self.launch(|| library::edit(action == Notes).is_ok()),
            }
        } else if let Some(id) = self.selected() {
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
        if self.mode.get() == Mode::Files && self.file_key(key, repeat) {
            return true;
        }
        if self.mode.get() == Mode::Volume {
            self.volume_key(key, repeat);
            return true;
        }
        unsafe {
            if let Mode::Calendar(date) = self.mode.get() {
                let next = match key {
                    VK_LEFT => date.checked_sub_days(Days::new(1)),
                    VK_RIGHT => date.checked_add_days(Days::new(1)),
                    VK_UP => date.checked_sub_days(Days::new(7)),
                    VK_DOWN => date.checked_add_days(Days::new(7)),
                    VK_PRIOR | VK_NEXT => Some(launcher::shift_month(date, key == VK_NEXT)),
                    VK_HOME => Some(launcher::today()),
                    _ => None,
                };
                if let Some(day) = next {
                    self.mode.set(Mode::Calendar(day));
                    InvalidateRect(self.window, null(), 0);
                    return true;
                }
            }
            match key {
                VK_D if self.mode.get() == Mode::Home && GetKeyState(VK_CONTROL as i32) < 0 => {
                    if !repeat {
                        let i = self.selection();
                        if self.launcher.borrow_mut().toggle_pin(i).is_err() {
                            self.status.set("Could not save pins");
                            self.invalidate_panel(FOOT, HEIGHT);
                        } else {
                            self.update(false, true);
                        }
                    }
                }
                VK_F if self.mode.get() == Mode::Home && GetKeyState(VK_CONTROL as i32) < 0 => {
                    let query = self.launcher.borrow().query.clone();
                    self.open_files(&query);
                }
                VK_K if self.mode.get() == Mode::Home && GetKeyState(VK_CONTROL as i32) < 0 => {
                    self.set_query("> ");
                }
                VK_ESCAPE => {
                    if !repeat {
                        self.back()
                    }
                }
                VK_BACK
                    if self.mode.get() != Mode::Home && GetWindowTextLengthW(self.edit) == 0 =>
                {
                    self.back()
                }
                VK_RETURN => {
                    if !repeat {
                        self.activate();
                    }
                }
                VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT => {
                    self.live_sort.set(false);
                    self.status.set("");
                    let count = SendMessageW(self.list, LB_GETCOUNT, 0, 0);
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
                        if self.mode.get() == Mode::Files {
                            self.file_selection();
                            return true;
                        }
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
            WM_TIMER if wp == overlay::CHECK_TIMER => {
                app.overlay.check(hwnd, GetForegroundWindow())
            }
            files::RESULTS if app.mode.get() == Mode::Files => app.file_results(),
            files::PREVIEW if app.mode.get() == Mode::Files => {
                if app
                    .browser
                    .borrow_mut()
                    .as_mut()
                    .is_some_and(|f| f.receive_preview())
                {
                    app.invalidate_area(files::DIVIDER, BANNER, WIDTH, FOOT);
                }
            }
            apps::CHANGED => app.schedule_scan(),
            WM_TIMER if wp == apps::RESCAN_TIMER => {
                KillTimer(hwnd, apps::RESCAN_TIMER);
                app.scan_apps();
            }
            apps::READY => app.apps_ready(wp != 0),
            apps::ICON_READY if IsWindowVisible(hwnd) != 0 && app.mode.get() == Mode::Home => {
                let top = app.top();
                let home = app.launcher.borrow();
                if let Some(row) = home
                    .hits
                    .iter()
                    .skip(top)
                    .take(COUNT as usize)
                    .position(|h| h.action == Action::Open(wp))
                {
                    app.invalidate_row(row, 18, 53);
                }
            }
            WM_HOTKEY if wp as u32 == app.shortcut.get() => {
                if IsWindowVisible(hwnd) != 0 {
                    app.hide()
                } else {
                    app.show()
                }
            }
            WM_HOTKEY => app.run_shortcut(wp as u32),
            clipboard::READY
                if IsWindowVisible(hwnd) != 0 && app.launcher.borrow().history.is_some() =>
            {
                app.update(false, true)
            }
            WM_TIMER if wp == 3 => {
                KillTimer(hwnd, 3);
                app.notify("Focus complete. Time for a break.");
            }
            WM_ACTIVATE if wp as u16 == WA_INACTIVE as u16 && IsWindowVisible(hwnd) != 0 => {
                app.hide()
            }
            WM_SETFOCUS if matches!(app.mode.get(), Mode::Home | Mode::Zap | Mode::Files) => {
                SetFocus(app.edit);
            }
            WM_TIMER if wp == 2 && app.mode.get() == Mode::Volume => app.poll_volume(),
            WM_TIMER if wp == 1 && IsWindowVisible(hwnd) != 0 && app.mode.get() == Mode::Zap => {
                SetTimer(hwnd, 1, 1000, None);
                app.update(true, app.live_sort.get());
            }
            WM_COMMAND => match (lp as HWND, (wp >> 16) as u32) {
                (h, EN_CHANGE)
                    if h == app.edit && !app.changing.get() && IsWindowVisible(hwnd) != 0 =>
                {
                    if !app.status.replace("").is_empty() {
                        app.invalidate_panel(FOOT, HEIGHT);
                    }
                    let live = app.live_sort.get();
                    app.update(false, true);
                    if live != app.live_sort.get() {
                        app.invalidate_panel(BANNER, TOP);
                    }
                }
                (h, LBN_SELCHANGE) if h == app.list => {
                    app.live_sort.set(false);
                    app.status.set("");
                    SetFocus(app.edit);
                    if app.mode.get() == Mode::Files {
                        app.file_selection();
                    } else {
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
                (h, LBN_DBLCLK)
                    if h == app.list && matches!(app.mode.get(), Mode::Home | Mode::Files) =>
                {
                    app.activate()
                }
                _ => {}
            },
            WM_CAPTURECHANGED if app.mode.get() == Mode::Volume => {
                app.mixer.borrow_mut().dragging = false
            }
            WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP if app.mode.get() == Mode::Volume => {
                if msg == WM_LBUTTONUP {
                    if GetCapture() == hwnd {
                        ReleaseCapture();
                    } else {
                        let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
                        let px = |n| app.view.borrow().px(n);
                        if (px(8)..px(44)).contains(&y) {
                            if (px(612)..px(660)).contains(&x) {
                                app.back();
                            } else if (px(510)..px(600)).contains(&x) {
                                app.switch(Mode::Volume);
                            }
                        }
                    }
                } else if msg == WM_LBUTTONDOWN || GetCapture() == hwnd {
                    app.volume_pointer(
                        lp as i16 as i32,
                        (lp >> 16) as i16 as i32,
                        msg == WM_LBUTTONDOWN,
                    );
                }
            }
            WM_LBUTTONUP => {
                let (x, y) = ((lp as u16) as i32, (lp >> 16) as i32);
                let px = |v| app.view.borrow().px(v);
                if app.mode.get() == Mode::Files
                    && y < px(BANNER)
                    && (px(470)..px(611)).contains(&x)
                {
                    app.filter_menu();
                } else if app.mode.get() == Mode::Files && y >= px(FOOT) {
                    if x >= px(530) {
                        app.file_menu();
                    } else if x >= px(245) && x < px(480) {
                        app.file_action(2);
                    }
                } else if app.mode.get() == Mode::Home
                    && x >= px(491)
                    && y < px(BANNER)
                    && x < px(612)
                {
                    app.open_files("");
                } else if x >= px(612) && y < px(BANNER) {
                    app.back();
                } else if app.mode.get() == Mode::Home
                    && x >= px(310)
                    && x < px(480)
                    && y >= px(FOOT)
                {
                    app.set_query("> ");
                } else if x >= px(488) && y >= px(FOOT) {
                    app.activate();
                } else if let Mode::Calendar(date) = app.mode.get() {
                    let day = app.view.borrow().calendar_click(date, x, y);
                    if let Some(day) = day {
                        app.mode.set(Mode::Calendar(day));
                        InvalidateRect(hwnd, null(), 0);
                    }
                }
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
                let dc = wp as HDC;
                SetTextColor(dc, TEXT);
                let color = if msg == WM_CTLCOLOREDIT {
                    HEADER
                } else {
                    SURFACE
                };
                SetBkColor(dc, color);
                SetDCBrushColor(dc, color);
                return GetStockObject(DC_BRUSH) as isize;
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                let mut paint = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut paint);
                app.view.borrow().present(app);
                EndPaint(hwnd, &paint);
            }
            WM_DRAWITEM => {
                let item = &*(lp as *const DRAWITEMSTRUCT);
                buffered(item.hDC, &item.rcItem, |dc| {
                    let item = DRAWITEMSTRUCT { hDC: dc, ..*item };
                    let mut view = app.view.borrow_mut();
                    match app.mode.get() {
                        Mode::Home => view.launch_row(&item, &app.launcher.borrow()),
                        Mode::Files => {
                            if let Some(browser) = app.browser.borrow().as_ref() {
                                view.file_row(&item, browser);
                            }
                        }
                        Mode::Zap => view.row(&item, &app.data.borrow()),
                        Mode::Calendar(_) | Mode::Volume => {}
                    }
                });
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
                let startup = std::env::current_exe()
                    .and_then(|path| startup::enabled(&path).map(|enabled| (path, enabled)));
                let flags = match &startup {
                    Ok((_, true)) => MF_CHECKED,
                    Ok((_, false)) => MF_UNCHECKED,
                    Err(_) => MF_GRAYED,
                };
                AppendMenuW(menu, MF_STRING | flags, 4, w!("Start with Windows"));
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
                    4 => {
                        if let Err(error) = startup.and_then(|(path, on)| startup::set(&path, !on))
                        {
                            let message: Vec<_> =
                                format!("Could not change Start with Windows.\n\n{error}\0")
                                    .encode_utf16()
                                    .collect();
                            MessageBoxW(hwnd, message.as_ptr(), w!("PZap"), MB_ICONERROR);
                        }
                    }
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
    use windows_sys::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
    };
    unsafe {
        // This executable is self-contained. Resolve unqualified DLLs in System32.
        if SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) == 0 {
            MessageBoxW(
                null_mut(),
                w!("Windows could not set the library search path."),
                w!("Startup error"),
                MB_ICONERROR,
            );
            return;
        }
        let instance = GetModuleHandleW(null());
        let class = w!("PZap.Picker");
        let tray_only =
            std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--tray"));
        let existing = FindWindowW(class, null());
        if !existing.is_null() {
            if !tray_only {
                SetForegroundWindow(existing);
                PostMessageW(existing, OPEN, 0, 0);
            }
            return;
        }
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
        };
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        use windows_sys::Win32::Graphics::GdiPlus::{
            GdiplusShutdown, GdiplusStartup, GdiplusStartupInput,
        };
        let mut gdip = 0;
        let options = GdiplusStartupInput {
            GdiplusVersion: 1,
            SuppressExternalCodecs: 1,
            ..Default::default()
        };
        GdiplusStartup(&mut gdip, &options, null_mut());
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
            WS_EX_TOOLWINDOW | WS_EX_LAYERED,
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
                WS_EX_LAYERED,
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
            (LBS_OWNERDRAWFIXED | LBS_NODATA | LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32,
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
        // Only the children use constant alpha. The parent is published with
        // UpdateLayeredWindow so each dot can reveal the live desktop.
        SetLayeredWindowAttributes(edit, 0, 255, LWA_ALPHA);
        SetLayeredWindowAttributes(list, 0, SURFACE_ALPHA, LWA_ALPHA);
        let buffered_paint = BufferedPaintInit() >= 0;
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
            (DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE as i32),
        ] {
            DwmSetWindowAttribute(window, attribute as u32, (&raw const value).cast(), 4);
        }
        SendMessageW(edit, EM_SETLIMITTEXT, 256, 0);
        SetWindowSubclass(edit, Some(search_hint), 1, (&raw const app) as usize);
        let watch = apps::Watch::start(window);
        app.scan_apps();
        app.launcher.borrow_mut().choices = library::Choices::load();
        app.launcher.borrow_mut().pins = library::pins();
        if let Some(keys) = shortcut::register_saved(window) {
            app.shortcut.set(keys);
        } else if !tray_only {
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
        app.reload_shortcuts();
        if tray_only {
            // Consume a startup SW_HIDE before the user presses the first hotkey.
            ShowWindow(window, SW_HIDE);
        } else {
            app.show();
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_MOUSEWHEEL {
                if matches!(app.mode.get(), Mode::Calendar(_) | Mode::Volume) {
                    app.key(
                        if (msg.wParam >> 16) as i16 > 0 {
                            VK_PRIOR
                        } else {
                            VK_NEXT
                        },
                        false,
                    );
                    continue;
                }
                app.live_sort.set(false);
                let delta = (msg.wParam >> 16) as i16;
                let top = SendMessageW(list, LB_GETTOPINDEX, 0, 0);
                let last = (SendMessageW(list, LB_GETCOUNT, 0, 0) - COUNT as isize).max(0);
                let next = (top - 3 * delta.signum() as isize).clamp(0, last);
                SendMessageW(list, LB_SETTOPINDEX, next as usize, 0);
                let i = SendMessageW(list, LB_GETCURSEL, 0, 0);
                if i < next || i >= next + COUNT as isize {
                    if app.mode.get() == Mode::Files {
                        let selected = i.clamp(next, next + COUNT as isize - 1);
                        SendMessageW(list, LB_SETCURSEL, selected as usize, 0);
                        app.file_selection();
                    } else {
                        SendMessageW(list, LB_SETCURSEL, usize::MAX, 0);
                    }
                    InvalidateRect(window, null(), 0);
                }
                continue;
            }
            if msg.hwnd == list && msg.message == WM_LBUTTONDOWN {
                app.live_sort.set(false);
            }
            if msg.message == WM_KEYDOWN
                && (msg.hwnd == edit || msg.hwnd == list || msg.hwnd == window)
                && app.key(msg.wParam as u16, msg.lParam & (1 << 30) != 0)
            {
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        drop(watch);
        drop(app);
        if buffered_paint {
            BufferedPaintUnInit();
        }
        if gdip != 0 {
            GdiplusShutdown(gdip);
        }
        if com {
            CoUninitialize();
        }
    }
}
