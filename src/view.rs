use super::*;
use std::{collections::HashMap, os::windows::io::AsRawHandle};
use windows_sys::Win32::System::Threading::QueryFullProcessImageNameW;

pub const WIDTH: i32 = 680;
pub const ROW: i32 = 44;
pub const TOP: i32 = 102;
pub const COUNT: i32 = 7;
pub const FOOT: i32 = TOP + ROW * COUNT + 8;
pub const HEIGHT: i32 = FOOT + 50;

// Use 90% of the design size, rounding only after monitor scaling.
pub fn scaled(n: i32, dpi: i32) -> i32 {
    (n * dpi * 9 + 480) / 960
}

// GDI COLORREF uses BGR.
pub const TEXT: u32 = 0xf5f5f5;
const DIM: u32 = 0xababab;
const GREEN: u32 = 0xc5e95c;
const RED: u32 = 0x9696ff;
const LINE: u32 = 0x242424;

// Keep the search hint legible on black.
pub unsafe extern "system" fn search_hint(
    edit: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        let result = DefSubclassProc(edit, msg, wp, lp);
        if msg == WM_PAINT && GetWindowTextLengthW(edit) == 0 {
            let dc = GetDC(edit);
            let old = SelectObject(dc, SendMessageW(edit, WM_GETFONT, 0, 0) as HFONT);
            SetTextColor(dc, DIM);
            SetBkMode(dc, TRANSPARENT as i32);
            let mut r = RECT::default();
            SendMessageW(edit, EM_GETRECT, 0, (&raw mut r) as isize);
            DrawTextW(
                dc,
                w!("Search processes by name or PID"),
                -1,
                &mut r,
                DT_SINGLELINE | DT_NOPREFIX,
            );
            SelectObject(dc, old);
            ReleaseDC(edit, dc);
        }
        result
    }
}

#[derive(Default)]
pub struct View {
    dpi: i32,
    search: HFONT,
    name: HFONT,
    body: HFONT,
    small: HFONT,
    symbol: HFONT,
    icons: HashMap<Id, HICON>,
}

impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            for font in [self.search, self.name, self.body, self.small, self.symbol] {
                DeleteObject(font);
            }
            for &icon in self.icons.values() {
                if !icon.is_null() {
                    DestroyIcon(icon);
                }
            }
        }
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
    pub fn px(&self, n: i32) -> i32 {
        scaled(n, self.dpi)
    }

    pub fn layout(&mut self, app: &App, dpi: i32) {
        unsafe {
            let font = |size: i32, weight, face| {
                CreateFontW(
                    -scaled(size, dpi),
                    0,
                    0,
                    0,
                    weight,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    face,
                )
            };
            let next = Self {
                dpi,
                search: font(20, 400, w!("Segoe UI")),
                name: font(15, 600, w!("Segoe UI")),
                body: font(14, 400, w!("Segoe UI")),
                small: font(13, 600, w!("Segoe UI")),
                symbol: font(20, 400, w!("Segoe MDL2 Assets")),
                icons: HashMap::new(),
            };
            SendMessageW(app.edit, WM_SETFONT, next.search as usize, 0);
            *self = next;
            MoveWindow(
                app.edit,
                self.px(56),
                self.px(18),
                self.px(545),
                self.px(30),
                0,
            );
            let height = self.px(ROW);
            SendMessageW(app.list, LB_SETITEMHEIGHT, 0, height as isize);
            MoveWindow(app.list, 0, self.px(TOP), self.px(WIDTH), height * COUNT, 0);
        }
    }

    pub fn panel(&self, dc: HDC, info: &Processes, status: &str, selected: bool, live: bool) {
        let c = Canvas {
            dc,
            view: self,
            y: 0,
        };
        c.fill(0, 0, WIDTH, HEIGHT, 0, 0);
        c.label(24, 0, 52, 64, "\u{e721}", self.symbol, DIM, DT_LEFT);
        c.key(616, 20, 40, "Esc", DIM);
        c.fill(0, 63, WIDTH, 1, LINE, 0);
        c.label(24, 64, 315, TOP, "Process", self.small, DIM, DT_LEFT);
        let cpu = if live { "↓ CPU" } else { "CPU" };
        for (x, title) in [(398, "PID"), (515, cpu), (654, "Memory")] {
            c.label(x - 100, 64, x, TOP, title, self.small, DIM, DT_RIGHT);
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
        c.fill(0, FOOT, WIDTH, 1, LINE, 0);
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
        c.key(334, FOOT + 13, 24, "↑", TEXT);
        c.key(363, FOOT + 13, 24, "↓", TEXT);
        c.label(397, FOOT, 471, HEIGHT, "Navigate", self.body, DIM, DT_LEFT);
        let color = if selected { RED } else { DIM };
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

    pub fn row(&mut self, item: &DRAWITEMSTRUCT, data: &Processes) {
        let Some(&id) = data.matches.get(item.itemID as usize) else {
            return;
        };
        let p = &data.all[&id];
        let icon = *self.icons.entry(id).or_insert_with(|| icon_for(id));
        let selected = item.itemState & ODS_SELECTED != 0;
        let c = Canvas {
            dc: item.hDC,
            view: self,
            y: item.rcItem.top,
        };
        c.fill(0, 0, WIDTH, ROW, 0, 0);
        if selected {
            c.fill(10, 1, WIDTH - 20, ROW - 2, 0x222222, 14);
        }
        if icon.is_null() {
            c.label(22, 0, 48, ROW, "\u{eCAA}", self.symbol, DIM, DT_CENTER);
        } else {
            unsafe {
                DrawIconEx(
                    item.hDC,
                    self.px(24),
                    c.y + self.px(11),
                    icon,
                    self.px(22),
                    self.px(22),
                    0,
                    null_mut(),
                    DI_NORMAL,
                );
            }
        }
        c.label(60, 0, 312, ROW, &p.name, self.name, TEXT, DT_LEFT);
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
                GREEN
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

struct Canvas<'a> {
    dc: HDC,
    view: &'a View,
    y: i32,
}

impl Canvas<'_> {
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
            let brush = GetStockObject(DC_BRUSH);
            SetDCBrushColor(self.dc, color);
            if round == 0 {
                FillRect(self.dc, &r, brush);
            } else {
                let pen = SelectObject(self.dc, GetStockObject(NULL_PEN));
                let old = SelectObject(self.dc, brush);
                let d = self.view.px(round);
                RoundRect(self.dc, r.left, r.top, r.right + 1, r.bottom + 1, d, d);
                SelectObject(self.dc, old);
                SelectObject(self.dc, pen);
            }
        }
    }

    fn key(&self, x: i32, y: i32, width: i32, text: &str, color: u32) {
        self.fill(x, y, width, 24, LINE, 10);
        self.label(
            x,
            y - 1,
            x + width,
            y + 23,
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
        font: HFONT,
        color: u32,
        align: u32,
    ) {
        let mut rect = self.rect(x, y, right, bottom);
        let text: Vec<_> = text.encode_utf16().collect();
        unsafe {
            let old = SelectObject(self.dc, font);
            SetBkMode(self.dc, TRANSPARENT as i32);
            SetTextColor(self.dc, color);
            DrawTextW(
                self.dc,
                text.as_ptr(),
                text.len() as i32,
                &mut rect,
                DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX | align,
            );
            SelectObject(self.dc, old);
        }
    }
}
