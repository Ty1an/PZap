use super::*;
use crate::fonts::Font;
use std::{collections::HashMap, os::windows::io::AsRawHandle};
use windows_sys::Win32::Graphics::GdiPlus as gp;
use windows_sys::Win32::System::Threading::QueryFullProcessImageNameW;

pub const WIDTH: i32 = 680;
pub const ROW: i32 = 48;
pub const BANNER: i32 = 52;
pub const TOP: i32 = BANNER + 38;
pub const COUNT: i32 = 7;
pub const FOOT: i32 = TOP + ROW * COUNT + 8;
pub const HEIGHT: i32 = FOOT + 50;

pub fn scaled(n: i32, dpi: i32) -> i32 {
    (n * dpi + 48) / 96
}

// GDI COLORREF uses BGR.
pub const SURFACE: u32 = 0x110d0d;
pub const SURFACE_ALPHA: u8 = 240;
pub const HEADER: u32 = 0x131313;
const SMOKE: u32 = 0x121212;
const HEADER_INK: u32 = 0xe2e2e2;
pub const TEXT: u32 = 0xfaf9fa;
const DIM: u32 = 0xb1a7a5;
const RED: u32 = 0x9997ff;
const LINE: u32 = 0x2b2626;
const KEY: u32 = 0x201c1b;
const CORAL: u32 = 0x719aff;
const TILE: u32 = 0x262222;
const ACTIVE_TILE: u32 = 0x383131;
const SELECTED: u32 = 0x242121;

// Present the background, text and controls together in one copy.
pub fn buffered(dc: HDC, rect: &RECT, draw: impl FnOnce(HDC)) {
    unsafe {
        let mut offscreen = null_mut();
        let buffer = BeginBufferedPaint(dc, rect, BPBF_COMPATIBLEBITMAP, null(), &mut offscreen);
        if buffer == 0 {
            draw(dc);
        } else {
            draw(offscreen);
            EndBufferedPaint(buffer, 1);
        }
    }
}

pub unsafe extern "system" fn search_hint(
    edit: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let result = DefSubclassProc(edit, msg, wp, lp);
        if msg == WM_PAINT && GetWindowTextLengthW(edit) == 0 {
            let dc = GetDC(edit);
            let font = (*(data as *const App)).view.borrow().search;
            let mut rect = RECT::default();
            GetClientRect(edit, &mut rect);
            // Align the hint with the edit's text inset, clear of its caret.
            let margins = SendMessageW(edit, EM_GETMARGINS, 0, 0);
            rect.left += (margins & 0xffff) as i32 + 2;
            let hint = match (*(data as *const App)).mode.get() {
                Mode::Files => "Search files and folders…",
                Mode::Zap => "Search processes by name or PID",
                _ => "Search apps, commands, or files…",
            };
            draw_text(dc, rect, hint, font, DIM, DT_LEFT);
            ReleaseDC(edit, dc);
        }
        result
    }
}

// One DIB per open panel. Reuse it for typing and drags, then release
// its pixels (including previews) when the window closes.
struct Frame {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
}

impl Frame {
    fn new(w: i32, h: i32) -> Option<Self> {
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut bits = null_mut();
            let bitmap =
                CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                return None;
            }
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                DeleteObject(bitmap);
                return None;
            }
            let old = SelectObject(dc, bitmap);

            if old.is_null() {
                DeleteDC(dc);
                DeleteObject(bitmap);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                old,
                bits: bits.cast(),
            })
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}

#[derive(Default)]
pub struct View {
    frame: Cell<Option<Frame>>,
    dpi: i32,
    glass: Vec<u32>,
    edit: HFONT,
    search: Font,
    name: Font,
    body: Font,
    small: Font,
    symbol: Font,
    emoji: Font,
    icons: HashMap<Id, HICON>,
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.edit);
            for font in [
                self.search,
                self.name,
                self.body,
                self.small,
                self.symbol,
                self.emoji,
            ] {
                if !font.is_null() {
                    gp::GdipDeleteFont(font);
                }
            }
        }
        self.release_panel();
    }
}

fn icon_for(id: Id) -> HICON {
    let Ok(handle) = id.open(0) else {
        return null_mut();
    };
    let mut path = [0u16; 1024];
    let mut size = path.len() as u32;
    let mut icon = null_mut();
    unsafe {
        if QueryFullProcessImageNameW(handle.as_raw_handle(), 0, path.as_mut_ptr(), &mut size) != 0
            && path[1] == b':' as u16
        {
            ExtractIconExW(path.as_ptr(), 0, &mut icon, null_mut(), 1);
        }
    }
    icon
}

impl View {
    pub fn release_panel(&mut self) {
        self.frame.set(None);
        for (_, icon) in self.icons.drain() {
            if !icon.is_null() {
                unsafe {
                    DestroyIcon(icon);
                }
            }
        }
    }

    pub fn px(&self, n: i32) -> i32 {
        scaled(n, self.dpi)
    }

    pub fn layout(&mut self, app: &App, dpi: i32) {
        unsafe {
            // Keep DPI-dependent glass and fonts warm across tray toggles.
            if self.dpi == dpi {
                SendMessageW(app.edit, WM_SETFONT, self.edit as usize, 0);
                return;
            }
            let size = |em: f32| em * dpi as f32 / 96.0;
            let next = Self {
                frame: Cell::default(),
                dpi,
                glass: backdrop::header(dpi),
                edit: app.fonts.edit(scaled(18, dpi)),
                search: app.fonts.text(size(18.0)),
                name: app.fonts.medium(size(15.5)),
                body: app.fonts.text(size(13.5)),
                small: app.fonts.medium(size(13.0)),
                emoji: app.fonts.emoji(size(21.0)),
                symbol: app.fonts.symbols(size(18.0)),
                icons: HashMap::new(),
            };
            SendMessageW(app.edit, WM_SETFONT, next.edit as usize, 0);
            *self = next;
            let height = self.px(ROW);
            SendMessageW(app.list, LB_SETITEMHEIGHT, 0, height as isize);
            MoveWindow(app.list, 0, self.px(TOP), self.px(WIDTH), height * COUNT, 0);
        }
    }

    pub fn present(&self, app: &App) {
        if self.dpi == 0 {
            return;
        }
        let (w, h) = (self.px(WIDTH), self.px(HEIGHT));
        let Some(frame) = self.frame.take().or_else(|| Frame::new(w, h)) else {
            return;
        };
        unsafe {
            let dc = frame.dc;
            self.panel(dc, app);
            GdiFlush();
            let pixels = std::slice::from_raw_parts_mut(frame.bits, (w * h) as usize);
            // GDI leaves the high byte undefined. Convert the two background
            // paints to premultiplied BGRA and keep text and icons opaque.
            let alpha = SURFACE_ALPHA as u32;
            let channel = |n: u32| (n * alpha + 127) / 255;
            let surface = alpha << 24
                | channel(SURFACE & 255) << 16
                | channel((SURFACE >> 8) & 255) << 8
                | channel(SURFACE >> 16);
            let (header, body) = pixels.split_at_mut(self.glass.len());
            for (p, &glass) in header.iter_mut().zip(&self.glass) {
                *p = if *p & 0xffffff == SMOKE {
                    glass
                } else {
                    *p | 0xff000000
                };
            }
            // The child list supplies its own opacity. Keep alpha nonzero
            // under it for clicks and skip converting that part of the surface.
            let mut list = RECT::default();
            if GetWindowLongW(app.list, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
                GetClientRect(app.list, &mut list);
            }
            let top = self.px(TOP) - self.px(BANNER);
            for (y, line) in body.chunks_exact_mut(w as usize).enumerate() {
                let covered = if (top..top + list.bottom).contains(&(y as i32)) {
                    list.right.min(w) as usize
                } else {
                    0
                };
                let (under, visible) = line.split_at_mut(covered);
                under.fill(0x01000000);
                for p in visible {
                    *p = if *p & 0xffffff == SURFACE.swap_bytes() >> 8 {
                        surface
                    } else {
                        *p | 0xff000000
                    };
                }
            }
            backdrop::round_corners(pixels, w, h, self.px(13));
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(
                app.window,
                null_mut(),
                null(),
                &SIZE { cx: w, cy: h },
                dc,
                &POINT::default(),
                0,
                &blend,
                ULW_ALPHA,
            );
            self.frame.set(Some(frame));
        }
    }

    fn panel(&self, dc: HDC, app: &App) {
        let c = Canvas {
            dc,
            view: self,
            y: 0,
        };
        c.fill(0, 0, WIDTH, HEIGHT, SURFACE, 0);
        c.fill(0, 0, WIDTH, BANNER, SMOKE, 0);
        c.key(616, 14, 40, "Esc", HEADER_INK);
        c.fill(24, FOOT, WIDTH - 48, 1, LINE, 0);
        if matches!(app.mode.get(), Mode::Home | Mode::Zap | Mode::Files) {
            c.fill(14, 7, 374, 38, 0x353535, 22);
            c.fill(15, 8, 372, 36, HEADER, 20);
            c.label(18, 0, 52, BANNER, "\u{e721}", self.symbol, TEXT, DT_CENTER);
        }
        if app.mode.get() == Mode::Files {
            if let Some(files) = app.browser.borrow().as_ref() {
                self.files(&c, files, app.selection(), app.status.get());
            }
            return;
        }
        if app.mode.get() == Mode::Volume {
            self.volume(&c, &app.mixer.borrow(), app.status.get());
            return;
        }
        if let Mode::Calendar(date) = app.mode.get() {
            self.calendar(&c, date, app.status.get());
            return;
        }
        let status = app.status.get();
        let selected = app.selection();

        if app.mode.get() == Mode::Home {
            let home = app.launcher.borrow();
            c.label(
                476, 0, 542, BANNER, "Files", self.body, HEADER_INK, DT_RIGHT,
            );
            c.key(552, 14, 56, "Ctrl+F", HEADER_INK);
            c.label(310, FOOT, 405, HEIGHT, "Commands", self.body, DIM, DT_RIGHT);
            c.key(414, FOOT + 13, 57, "Ctrl+K", DIM);
            c.fill(489, FOOT + 15, 1, 20, LINE, 0);
            c.label(
                24,
                BANNER,
                400,
                TOP,
                if home.hits.first().is_some_and(|h| h.action == Action::Copy) {
                    "Answer"
                } else {
                    if home.query.is_empty() {
                        "Quick access"
                    } else {
                        "Best matches"
                    }
                },
                self.small,
                DIM,
                DT_LEFT,
            );
            if let Some(hit) = home.hits.get(selected)
                && matches!(hit.action, Action::Open(_) | Action::Symbol(_))
            {
                let pin = if hit.kind == "Pinned" {
                    "Unpin   Ctrl+D"
                } else {
                    "Pin   Ctrl+D"
                };
                c.label(420, BANNER, 654, TOP, pin, self.body, DIM, DT_RIGHT);
            }
            let count = if home.hits.get(selected).is_some_and(|hit| match hit.action {
                Action::Symbol(_) | Action::Clip(_) => true,
                Action::Saved(i) => home.library[i].kind == library::Kind::Snippet,
                _ => false,
            }) {
                "Copy   Ctrl+Enter".into()
            } else if home.index.programs.get().is_none() {
                "Loading apps…".to_string()
            } else if home.index.list().is_empty() {
                "Type refresh to rescan apps".into()
            } else {
                let n = home.index.list().len();
                format!("{n} app{}", if n == 1 { "" } else { "s" })
            };
            if home.hits.is_empty() {
                c.label(
                    0,
                    TOP,
                    WIDTH,
                    FOOT,
                    if home.history.as_ref().is_some_and(|h| h.get().is_none()) {
                        "Loading clipboard…"
                    } else {
                        "No matches"
                    },
                    self.name,
                    DIM,
                    DT_CENTER,
                );
            }
            if status.is_empty() {
                c.label(
                    19,
                    FOOT,
                    43,
                    HEIGHT,
                    "\u{e945}",
                    self.symbol,
                    CORAL,
                    DT_CENTER,
                );
                c.label(49, FOOT, 99, HEIGHT, "PZap", self.small, TEXT, DT_LEFT);
                c.label(100, FOOT, 289, HEIGHT, &count, self.body, DIM, DT_LEFT);
            } else {
                c.label(24, FOOT, 325, HEIGHT, status, self.body, RED, DT_LEFT);
            }
            let action = home.hits.get(selected).map(|h| h.action);
            let (label, color) = match action {
                Some(Action::Copy) => ("Copy", CORAL),
                Some(Action::Saved(i)) if home.library[i].kind == library::Kind::Snippet => {
                    ("Paste", CORAL)
                }
                Some(Action::Symbol(_) | Action::Clip(_)) => ("Paste", CORAL),
                Some(Action::Note) => ("Save", CORAL),
                Some(Action::Focus(0)) => ("Stop", TEXT),
                Some(Action::Focus(_)) => ("Start", CORAL),
                Some(Action::Arrange(_)) => ("Apply", TEXT),
                Some(Action::Refresh) => ("Refresh", TEXT),
                Some(Action::ResetRanking) => ("Reset…", RED),
                None => ("Open", DIM),
                _ => ("Open", TEXT),
            };
            c.label(488, FOOT, 594, HEIGHT, label, self.small, color, DT_RIGHT);
            c.key(604, FOOT + 13, 52, "Enter", color);
            return;
        }
        c.key(334, FOOT + 13, 24, "↑", TEXT);
        c.key(363, FOOT + 13, 24, "↓", TEXT);
        c.label(397, FOOT, 471, HEIGHT, "Navigate", self.body, DIM, DT_LEFT);
        let info = app.data.borrow();
        let live = app.live_sort.get();
        c.label(24, BANNER, 315, TOP, "Process", self.small, DIM, DT_LEFT);
        let cpu = if live { "↓ CPU" } else { "CPU" };
        for (x, title) in [(398, "PID"), (515, cpu), (654, "Memory")] {
            c.label(x - 100, BANNER, x, TOP, title, self.small, DIM, DT_RIGHT);
        }
        if info.matches.is_empty() {
            c.label(
                0,
                TOP,
                WIDTH,
                FOOT,
                "No matching processes",
                self.name,
                DIM,
                DT_CENTER,
            );
        }
        if status.is_empty() {
            let n = info.matches.len();
            let count = if n == info.all.len() {
                format!("{n} processes")
            } else {
                format!("{n} of {} processes", info.all.len())
            };
            c.label(24, FOOT, 325, HEIGHT, &count, self.body, DIM, DT_LEFT);
        } else {
            c.label(22, FOOT, 325, HEIGHT, status, self.body, RED, DT_LEFT);
        }
        let color = if selected != usize::MAX { RED } else { DIM };
        c.label(
            488,
            FOOT,
            594,
            HEIGHT,
            "End process",
            self.small,
            color,
            DT_RIGHT,
        );
        c.key(604, FOOT + 13, 52, "Enter", color);
    }

    pub fn launch_row(&self, item: &DRAWITEMSTRUCT, home: &Launcher) {
        let Some(hit) = home.hits.get(item.itemID as usize) else {
            return;
        };
        let c = Canvas {
            dc: item.hDC,
            view: self,
            y: item.rcItem.top,
        };
        c.row_background(item);
        let mut icon = null_mut();
        let symbol = match hit.action {
            Action::Zap => "\u{e945}",
            Action::Calendar => "\u{e787}",
            Action::Copy => "\u{e8c8}",
            Action::Volume => "\u{e767}",
            Action::System("ms-settings:sound") => "\u{e7f6}",
            Action::Symbol(glyph) => glyph,
            Action::Arrange(_) => "\u{e8a7}",
            Action::Focus(_) => "\u{e916}",
            Action::Browse("emoji ") => "\u{e899}",
            Action::Browse(_) | Action::Clip(_) => "\u{e77f}",
            Action::Notes | Action::Note => "\u{e70b}",
            Action::Shortcut => "\u{e765}",
            Action::FileSearch => "\u{e721}",
            Action::Saved(_) | Action::EditLibrary => "\u{e71b}",
            Action::System(_) | Action::WindowsKey(_) => "\u{e713}",
            Action::Refresh | Action::ResetRanking => "\u{e72c}",
            Action::Open(i) => {
                icon = home.index.icon(i);
                "\u{ecaa}"
            }
        };
        if let Action::Symbol(glyph) = hit.action {
            // GDI+ draws joined emoji as separate glyphs. Keep the full sequence for paste.
            let icon = glyph.split('\u{200d}').next().unwrap_or(glyph);
            c.label(15, 0, 57, ROW, icon, self.emoji, TEXT, DT_CENTER);
        } else {
            let selected = item.itemState & ODS_SELECTED != 0;
            c.icon(icon, symbol, if selected { CORAL } else { 0xd4cece });
        }
        let font = if hit.action == Action::Copy {
            self.search
        } else {
            self.name
        };
        c.label(66, 0, 525, ROW, &hit.title, font, TEXT, DT_LEFT);
        if home.query.is_empty() {
            let hint = match hit.action {
                Action::FileSearch => "Browse and preview",
                Action::Zap => "Running processes",
                Action::Volume => "Outputs and apps",
                Action::Calendar => "Browse dates",
                _ => "",
            };
            if !hint.is_empty() {
                c.label(204, 0, 510, ROW, hint, self.body, DIM, DT_LEFT);
            }
        }
        if home.query.is_empty() && hit.kind == "Command" {
            let keyword = match hit.action {
                Action::FileSearch => "files",
                Action::Zap => "kill",
                Action::Calendar => "cal",
                Action::Volume => "mixer",
                _ => "",
            };
            let width = keyword.len() as i32 * 8 + 16;
            c.key(654 - width, 12, width, keyword, DIM);
        } else {
            c.label(535, 0, 654, ROW, hit.kind, self.body, DIM, DT_RIGHT);
        }
    }

    pub fn file_row(&self, item: &DRAWITEMSTRUCT, files: &files::Browser) {
        let Some(row) = files.rows.get(item.itemID as usize) else {
            return;
        };
        let c = Canvas {
            dc: item.hDC,
            view: self,
            y: item.rcItem.top,
        };
        c.row_background(item);
        let (symbol, color) = file_symbol(row.kind);
        if row.kind == files::Kind::Folder {
            c.fill(25, 16, 10, 5, 0x48a6ed, 4);
            c.fill(25, 18, 20, 14, 0x73ccff, 4);
            c.fill(25, 20, 20, 2, 0x47b5ff, 0);
        } else {
            c.label(20, 0, 50, ROW, symbol, self.symbol, color, DT_CENTER);
        }
        c.label(
            66,
            2,
            files::DIVIDER - 20,
            26,
            &row.name,
            self.name,
            TEXT,
            DT_LEFT,
        );
        let parent = row
            .path
            .parent()
            .and_then(|p| p.file_name())
            .unwrap_or_default()
            .to_string_lossy();
        c.label(
            66,
            23,
            files::DIVIDER - 20,
            44,
            &parent,
            self.body,
            DIM,
            DT_LEFT,
        );
    }

    fn files(&self, c: &Canvas, files: &files::Browser, selected: usize, status: &str) {
        use files::{DIVIDER, Preview};
        c.fill(474, 10, 131, 32, 0x242424, 16);
        c.label(
            484,
            10,
            581,
            42,
            files::FILTERS[files.filter],
            self.body,
            TEXT,
            DT_LEFT,
        );
        c.label(578, 10, 600, 42, "⌄", self.name, DIM, DT_CENTER);
        c.fill(DIVIDER, BANNER, 1, FOOT - BANNER, LINE, 0);
        let folder = files
            .folders
            .last()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy());
        let heading = folder.as_deref().unwrap_or(if files.pending {
            "Searching…"
        } else if files.rows.is_empty() {
            "Files"
        } else {
            "Files and folders"
        });
        c.label(20, BANNER, 237, TOP, heading, self.small, DIM, DT_LEFT);
        let n = files.rows.len();
        let count = if n == files::MAX_RESULTS {
            format!("{n}+")
        } else {
            n.to_string()
        };
        c.label(
            238,
            BANNER,
            DIVIDER - 20,
            TOP,
            &count,
            self.small,
            DIM,
            DT_RIGHT,
        );
        if files.rows.is_empty() && !files.pending {
            c.label(
                0,
                TOP,
                DIVIDER,
                FOOT,
                "No matches",
                self.name,
                DIM,
                DT_CENTER,
            );
        }
        if status.is_empty() {
            let hint = if files.limited {
                "F3   Search with Windows"
            } else if folder.is_some() {
                "Backspace   Parent folder"
            } else {
                "Tab   Filter"
            };
            c.label(20, FOOT, 238, HEIGHT, hint, self.body, DIM, DT_LEFT);
        } else {
            c.label(20, FOOT, 238, HEIGHT, status, self.body, RED, DT_LEFT);
        }
        c.label(
            245,
            FOOT,
            382,
            HEIGHT,
            "Show in Explorer",
            self.body,
            DIM,
            DT_RIGHT,
        );
        c.key(390, FOOT + 13, 82, "Ctrl+Enter", DIM);
        c.label(531, FOOT, 589, HEIGHT, "Actions", self.body, TEXT, DT_RIGHT);
        c.key(596, FOOT + 13, 63, "Ctrl+K", TEXT);
        let Some(row) = files.rows.get(selected) else {
            c.label(
                DIVIDER,
                BANNER,
                WIDTH,
                FOOT,
                if files.pending {
                    "Looking for files…"
                } else {
                    "Select a file to preview"
                },
                self.body,
                DIM,
                DT_CENTER,
            );
            return;
        };
        c.fill(327, 80, 336, 192, 0x131211, 16);
        match &files.preview {
            Some(Preview::Image(bitmap)) => c.thumbnail(bitmap.0 as _),
            Some(Preview::Text(text)) => {
                for (i, line) in text.lines().take(8).enumerate() {
                    let y = 90 + i as i32 * 21;
                    c.label(338, y, 650, y + 21, line, self.body, TEXT, DT_LEFT);
                }
            }
            _ => {
                let (symbol, color) = file_symbol(row.kind);
                c.label(340, 115, 650, 181, symbol, self.symbol, color, DT_CENTER);
                let hint = if files.preview.is_none() {
                    "Loading…"
                } else if row.kind == files::Kind::Folder {
                    "Enter to browse"
                } else {
                    "No preview available"
                };
                c.label(340, 173, 650, 207, hint, self.body, DIM, DT_CENTER);
            }
        }
        c.label(327, 277, 663, 313, &row.name, self.name, TEXT, DT_LEFT);
        c.fill(329, 315, 331, 1, LINE, 0);
        let path = row.path.parent().unwrap_or(&row.path).to_string_lossy();
        let path = if path.chars().count() > 30 {
            format!(
                "…{}",
                path.chars()
                    .skip(path.chars().count() - 27)
                    .collect::<String>()
            )
        } else {
            path.into_owned()
        };
        for (y, label, value) in [
            (320, "Location", &path),
            (349, "Size", &row.size_label()),
            (378, "Modified", &row.modified_label()),
        ] {
            c.label(327, y, 413, y + 28, label, self.body, DIM, DT_LEFT);
            c.label(413, y, 663, y + 28, value, self.body, TEXT, DT_RIGHT);
        }
        c.label(
            327,
            402,
            664,
            FOOT - 2,
            "Ctrl+Shift+C   Copy full path",
            self.body,
            CORAL,
            DT_LEFT,
        );
    }

    fn volume(&self, c: &Canvas, mix: &mixer::Mixer, status: &str) {
        use mixer::{END, START};
        c.label(24, 0, 400, BANNER, "Volume", self.search, TEXT, DT_LEFT);
        c.key(510, 14, 90, "F5  Refresh", HEADER_INK);
        c.label(
            24,
            BANNER,
            400,
            TOP,
            "Outputs and apps",
            self.small,
            DIM,
            DT_LEFT,
        );
        let range = mix.visible();
        if range.is_empty() {
            c.label(
                0,
                TOP,
                WIDTH,
                FOOT,
                "No audio outputs found",
                self.name,
                DIM,
                DT_CENTER,
            );
        } else {
            c.label(
                450,
                BANNER,
                654,
                TOP,
                &format!("{}–{} of {}", range.start + 1, range.end, mix.rows.len()),
                self.small,
                DIM,
                DT_RIGHT,
            );
        }
        let multiple_outputs = mix.rows.iter().filter(|r| r.is_output()).nth(1).is_some();
        for i in range {
            let row = &mix.rows[i];
            let y = TOP + (i - mix.top()) as i32 * ROW;
            let line = Canvas {
                dc: c.dc,
                view: self,
                y: self.px(y),
            };
            let active = i == mix.selected;
            line.selection(WIDTH, active);
            let glyph = if row.is_output() {
                "\u{e7f5}"
            } else if row.name == "System sounds" {
                "\u{ea8f}"
            } else {
                "\u{e8d6}"
            };
            line.icon(
                row.icon.0,
                glyph,
                if row.is_output() { CORAL } else { TEXT },
            );
            let ink = if row.muted { DIM } else { TEXT };
            let detail = row.is_output() || multiple_outputs;
            line.label(
                66,
                0,
                START - 18,
                if detail { 27 } else { ROW },
                &row.name,
                self.name,
                ink,
                DT_LEFT,
            );
            if detail {
                line.label(66, 23, START - 18, 45, &row.detail, self.body, DIM, DT_LEFT);
            }
            let thumb = mixer::thumb(row.level);
            let color = if row.muted {
                0x756b6a
            } else if active {
                CORAL
            } else {
                0xe4dfdf
            };
            line.fill(START, 22, END - START, 5, 0x343030, 5);
            if thumb > START {
                line.fill(START, 22, thumb - START, 5, color, (thumb - START).min(5));
            }
            if active && !row.muted {
                line.fill(thumb - 9, 15, 18, 18, 0x42385d, 18);
            }
            line.fill(thumb - 6, 18, 12, 12, ink, 12);
            line.label(
                END + 10,
                0,
                600,
                ROW,
                &format!("{}%", row.level),
                self.name,
                ink,
                DT_RIGHT,
            );
            let x = mixer::MUTE_X;
            let tile = if row.muted {
                0x20203e
            } else if active {
                ACTIVE_TILE
            } else {
                KEY
            };
            line.fill(x - 17, 7, 34, 34, tile, 18);
            line.label(
                x - 17,
                0,
                x + 17,
                ROW,
                if row.muted { "\u{e74f}" } else { "\u{e767}" },
                self.symbol,
                if row.muted { CORAL } else { 0xd4cece },
                DT_CENTER,
            );
        }
        if status.is_empty() {
            for (x, width, key, action) in [
                (24, 38, "↑ ↓", "Select"),
                (145, 46, "← →", "Volume"),
                (284, 56, "Space", "Mute"),
                (420, 96, "PgUp / PgDn", "Page"),
            ] {
                c.key(x, FOOT + 13, width, key, TEXT);
                c.label(
                    x + width + 10,
                    FOOT,
                    x + width + 80,
                    HEIGHT,
                    action,
                    self.body,
                    DIM,
                    DT_LEFT,
                );
            }
        } else {
            c.label(24, FOOT, 656, HEIGHT, status, self.body, RED, DT_LEFT);
        }
    }

    fn calendar(&self, c: &Canvas, date: NaiveDate, status: &str) {
        let today = launcher::today();
        c.label(
            24,
            0,
            480,
            BANNER,
            &date.format("%B %Y").to_string(),
            self.search,
            TEXT,
            DT_LEFT,
        );
        c.key(510, 14, 36, "‹", TEXT);
        c.key(554, 14, 36, "›", TEXT);
        for (i, day) in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
            .iter()
            .enumerate()
        {
            let x = 25 + i as i32 * 90;
            c.label(x, BANNER, x + 90, TOP, day, self.small, DIM, DT_CENTER);
        }
        for n in 0..42 {
            let Some(day) = calendar_day(date, n) else {
                continue;
            };
            let x = 25 + n % 7 * 90;
            let y = TOP + n / 7 * 56;
            if day == date {
                c.fill(x + 23, y + 4, 44, 42, CORAL, 20);
            }
            let color = if day == date {
                0
            } else if day == today {
                CORAL
            } else {
                TEXT
            };
            c.label(
                x,
                y,
                x + 90,
                y + 50,
                &day.day().to_string(),
                self.name,
                color,
                DT_CENTER,
            );
        }
        let hint = if status.is_empty() {
            "← ↑ ↓ →   Select day      PgUp / PgDn   Month      Home   Today"
        } else {
            status
        };
        c.label(24, FOOT, 472, HEIGHT, hint, self.body, DIM, DT_LEFT);
        c.label(
            478,
            FOOT,
            594,
            HEIGHT,
            "Copy date",
            self.small,
            TEXT,
            DT_RIGHT,
        );
        c.key(604, FOOT + 13, 52, "Enter", TEXT);
    }

    pub fn calendar_click(&self, date: NaiveDate, x: i32, y: i32) -> Option<NaiveDate> {
        let px = |v| self.px(v);
        if (px(8)..px(44)).contains(&y) && (px(510)..px(590)).contains(&x) {
            return Some(launcher::shift_month(date, x >= px(550)));
        }
        (0..42).find_map(|n| {
            let left = 25 + n % 7 * 90;
            let top = TOP + n / 7 * 56;
            if (px(left)..px(left + 90)).contains(&x) && (px(top)..px(top + 56)).contains(&y) {
                calendar_day(date, n)
            } else {
                None
            }
        })
    }

    pub fn row(&mut self, item: &DRAWITEMSTRUCT, data: &Processes) {
        let Some(&id) = data.matches.get(item.itemID as usize) else {
            return;
        };
        let p = &data.all[&id];
        let icon = *self.icons.entry(id).or_insert_with(|| icon_for(id));
        let c = Canvas {
            dc: item.hDC,
            view: self,
            y: item.rcItem.top,
        };
        c.row_background(item);
        c.icon(icon, "\u{ecaa}", DIM);
        c.label(66, 0, 312, ROW, &p.name, self.name, TEXT, DT_LEFT);
        c.label(
            314,
            0,
            398,
            ROW,
            &id.pid.to_string(),
            self.body,
            DIM,
            DT_RIGHT,
        );
        let cpu = p.cpu.map_or_else(|| "—".into(), |v| format!("{v:.1}%"));
        c.label(
            407,
            0,
            515,
            ROW,
            &cpu,
            self.body,
            if p.cpu.unwrap_or(0.0) >= 5.0 {
                CORAL
            } else {
                TEXT
            },
            DT_RIGHT,
        );
        let mb = p.memory as f64 / 1048576.0;
        let memory = if mb >= 1024.0 {
            format!("{:.2} GB", mb / 1024.0)
        } else {
            format!("{mb:.1} MB")
        };
        c.label(520, 0, 654, ROW, &memory, self.body, TEXT, DT_RIGHT);
    }
}

fn calendar_day(date: NaiveDate, n: i32) -> Option<NaiveDate> {
    let offset = date.with_day(1)?.weekday().num_days_from_monday() as i32;
    date.with_day((n - offset + 1) as u32)
}

fn file_symbol(kind: files::Kind) -> (&'static str, u32) {
    match kind {
        files::Kind::Folder => ("\u{e8b7}", 0x72caff),
        files::Kind::Image => ("\u{eb9f}", 0xe4b08a),
        files::Kind::Document => ("\u{e8a5}", 0xf3cd9e),
        files::Kind::Other => ("\u{e7c3}", DIM),
    }
}

struct Canvas<'a> {
    dc: HDC,
    view: &'a View,
    y: i32,
}

impl Canvas<'_> {
    fn thumbnail(&self, bitmap: HBITMAP) {
        use gp::*;
        unsafe {
            let mut image = null_mut();
            if GdipCreateBitmapFromHBITMAP(bitmap, null_mut(), &mut image) != Ok {
                return;
            }
            let (mut w, mut h) = (0, 0);
            GdipGetImageWidth(image.cast(), &mut w);
            GdipGetImageHeight(image.cast(), &mut h);
            let mut g = null_mut();
            if w > 0 && h > 0 && GdipCreateFromHDC(self.dc, &mut g) == Ok {
                let r = self.rect(332, 84, 658, 268);
                let scale = ((r.right - r.left) as f64 / w as f64)
                    .min((r.bottom - r.top) as f64 / h as f64);
                let (w, h) = (
                    (w as f64 * scale).round() as i32,
                    (h as f64 * scale).round() as i32,
                );
                GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
                GdipDrawImageRectI(
                    g,
                    image.cast(),
                    (r.left + r.right - w) / 2,
                    (r.top + r.bottom - h) / 2,
                    w,
                    h,
                );
                GdipDeleteGraphics(g);
            }
            GdipDisposeImage(image.cast());
        }
    }

    fn icon(&self, icon: HICON, symbol: &str, color: u32) {
        if icon.is_null() {
            self.label(19, 0, 53, ROW, symbol, self.view.symbol, color, DT_CENTER);
        } else {
            let px = |n| self.view.px(n);
            unsafe {
                DrawIconEx(
                    self.dc,
                    px(24),
                    self.y + px(12),
                    icon,
                    px(24),
                    px(24),
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
            }
        }
    }

    fn row_background(&self, item: &DRAWITEMSTRUCT) {
        self.fill(0, 0, WIDTH, ROW, SURFACE, 0);
        self.selection(
            item.rcItem.right * 96 / self.view.dpi,
            item.itemState & ODS_SELECTED != 0,
        );
    }

    fn selection(&self, width: i32, active: bool) {
        if active {
            self.fill(10, 1, width - 20, ROW - 2, SELECTED, 22);
            self.fill(10, 15, 3, 18, CORAL, 3);
        }
        self.fill(19, 7, 34, 34, if active { ACTIVE_TILE } else { TILE }, 18);
    }

    fn rect(&self, left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        let px = |n| self.view.px(n);
        RECT {
            left: px(left),
            top: self.y + px(top),
            right: px(right),
            bottom: self.y + px(bottom),
        }
    }

    fn fill(&self, x: i32, y: i32, w: i32, h: i32, color: u32, round: i32) {
        unsafe {
            let r = self.rect(x, y, x + w, y + h);
            if RectVisible(self.dc, &r) == 0 {
                return;
            }
            let brush = GetStockObject(DC_BRUSH);
            SetDCBrushColor(self.dc, color);
            if round == 0 {
                FillRect(self.dc, &r, brush);
            } else {
                self.rounded(r, self.view.px(round), color);
            }
        }
    }

    // GDI RoundRect leaves jagged corners on small keycaps and selections.
    fn rounded(&self, r: RECT, d: i32, color: u32) {
        use gp::*;
        paint(self.dc, color, |graphics, brush| unsafe {
            GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias);
            let mut path = null_mut();
            if GdipCreatePath(FillModeAlternate, &mut path) != Ok {
                return;
            }
            for (x, y, angle) in [
                (r.left, r.top, 180.0),
                (r.right - d, r.top, 270.0),
                (r.right - d, r.bottom - d, 0.0),
                (r.left, r.bottom - d, 90.0),
            ] {
                GdipAddPathArcI(path, x, y, d, d, angle, 90.0);
            }
            GdipClosePathFigure(path);
            GdipFillPath(graphics, brush, path);
            GdipDeletePath(path);
        });
    }

    fn key(&self, x: i32, y: i32, width: i32, text: &str, color: u32) {
        self.fill(x, y, width, 24, 0x383434, 12);
        self.fill(x + 1, y + 1, width - 2, 22, KEY, 10);
        self.label(
            x,
            y,
            x + width,
            y + 24,
            text,
            self.view.small,
            color,
            DT_CENTER,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn label(
        &self,
        x: i32,
        y: i32,
        right: i32,
        bottom: i32,
        text: &str,
        font: Font,
        color: u32,
        align: u32,
    ) {
        draw_text(
            self.dc,
            self.rect(x, y, right, bottom),
            text,
            font,
            color,
            align,
        );
    }
}

fn paint(dc: HDC, color: u32, draw: impl FnOnce(*mut gp::GpGraphics, *mut gp::GpBrush)) {
    use gp::*;
    unsafe {
        let (mut g, mut brush) = (null_mut(), null_mut());
        if GdipCreateFromHDC(dc, &mut g) != Ok {
            return;
        }
        let argb = 0xff000000 | (color.swap_bytes() >> 8);
        if GdipCreateSolidFill(argb, &mut brush) == Ok {
            draw(g, brush.cast());
            GdipDeleteBrush(brush.cast());
        }
        GdipDeleteGraphics(g);
    }
}

fn draw_text(dc: HDC, r: RECT, text: &str, font: Font, color: u32, align: u32) {
    use gp::*;
    unsafe {
        if RectVisible(dc, &r) == 0 {
            return;
        }
        let text: Vec<_> = text.encode_utf16().collect();
        if font.is_null() {
            return;
        }
        paint(dc, color, |g, brush| {
            let mut format = null_mut();
            if GdipStringFormatGetGenericTypographic(&mut format) != Ok {
                return;
            }
            GdipSetStringFormatFlags(
                format,
                StringFormatFlagsNoWrap | StringFormatFlagsNoFitBlackBox,
            );
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
            GdipSetStringFormatAlign(format, align as i32);
            GdipSetStringFormatLineAlign(format, StringAlignmentCenter);
            GdipSetStringFormatTrimming(format, StringTrimmingEllipsisCharacter);
            let rect = RectF {
                X: r.left as f32,
                Y: r.top as f32,
                Width: (r.right - r.left) as f32,
                Height: (r.bottom - r.top) as f32,
            };
            GdipDrawString(
                g,
                text.as_ptr(),
                text.len() as i32,
                font,
                &rect,
                format,
                brush,
            );
            GdipDeleteStringFormat(format);
        });
    }
}
