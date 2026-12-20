use nucleo_matcher::{
    Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};
use std::{
    cmp::Reverse,
    collections::VecDeque,
    fs,
    io::Read,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::{Arc, mpsc},
};
use windows::{
    Win32::{Foundation::SIZE, System::Com::*, UI::Shell::*},
    core::{Interface, PCWSTR},
};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::DeleteObject,
    Storage::FileSystem::*,
    UI::{Shell as shell, WindowsAndMessaging::*},
};

pub const RESULTS: u32 = WM_APP + 5;
pub const PREVIEW: u32 = WM_APP + 6;
pub const FILTERS: [&str; 4] = ["All types", "Images", "Documents", "Folders"];
// ponytail: bound the in-memory index. Browsing a folder searches it independently.
const LIMIT: usize = 75_000;
pub const MAX_RESULTS: usize = 250;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Image,
    Document,
    Folder,
    Other,
}

#[derive(Clone, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: u64,
    offline: bool,
}

impl Entry {
    fn read(path: PathBuf, meta: fs::Metadata) -> Option<Self> {
        let attrs = meta.file_attributes();
        if attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 {
            return None;
        }
        let name = path.file_name()?.to_string_lossy().into_owned();
        let kind = if meta.is_dir() {
            Kind::Folder
        } else {
            match path
                .extension()
                .and_then(|x| x.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "heic"
                | "avif" | "ico" => Kind::Image,
                "pdf" | "doc" | "docx" | "txt" | "md" | "rtf" | "ppt" | "pptx" | "xlsx" | "xls"
                | "csv" => Kind::Document,
                _ => Kind::Other,
            }
        };
        let offline = attrs
            & (FILE_ATTRIBUTE_OFFLINE
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
                | FILE_ATTRIBUTE_RECALL_ON_OPEN)
            != 0;
        Some(Self {
            path,
            name,
            kind,
            size: meta.len(),
            modified: meta.last_write_time(),
            offline,
        })
    }

    pub fn size_label(&self) -> String {
        if self.kind == Kind::Folder {
            return "Folder".into();
        }
        let n = self.size as f64;
        if n >= 1_073_741_824.0 {
            format!("{:.2} GB", n / 1_073_741_824.0)
        } else if n >= 1_048_576.0 {
            format!("{:.1} MB", n / 1_048_576.0)
        } else if n >= 1024.0 {
            format!("{:.1} KB", n / 1024.0)
        } else {
            format!("{} B", self.size)
        }
    }

    pub fn modified_label(&self) -> String {
        use windows_sys::Win32::{
            Foundation::{FILETIME, SYSTEMTIME},
            System::Time::FileTimeToSystemTime,
        };
        let ticks = self.modified;
        let utc = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut local = FILETIME::default();
        let mut t = SYSTEMTIME::default();
        unsafe {
            if FileTimeToLocalFileTime(&utc, &mut local) == 0
                || FileTimeToSystemTime(&local, &mut t) == 0
            {
                return "—".into();
            }
        }
        format!(
            "{}-{:02}-{:02}   {:02}:{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute
        )
    }
}

fn roots() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for id in [
        FOLDERID_Downloads,
        FOLDERID_Desktop,
        FOLDERID_Pictures,
        FOLDERID_Documents,
        FOLDERID_Music,
        FOLDERID_Videos,
    ] {
        unsafe {
            if let Ok(raw) = SHGetKnownFolderPath(&id, KF_FLAG_DONT_VERIFY, None) {
                let path = PathBuf::from(std::ffi::OsString::from_wide(raw.as_wide()));
                CoTaskMemFree(Some(raw.0.cast()));
                if !path.starts_with(r"\\") && !paths.contains(&path) {
                    paths.push(path);
                }
            }
        }
    }
    paths
}

fn scan(
    roots: Vec<PathBuf>,
    recursive: bool,
    alive: &std::sync::Weak<()>,
    mut progress: impl FnMut(&[Entry]),
) -> Vec<Entry> {
    let mut last = std::time::Instant::now();
    let mut all = Vec::new();
    let mut queue = VecDeque::from(roots);
    if recursive {
        for path in &queue {
            if let Ok(meta) = fs::metadata(path)
                && let Some(row) = Entry::read(path.clone(), meta)
            {
                all.push(row);
            }
        }
    }
    while let Some(folder) = queue.pop_front() {
        if alive.strong_count() == 0 || all.len() >= LIMIT {
            break;
        }
        let Ok(items) = fs::read_dir(folder) else {
            continue;
        };
        for item in items.flatten() {
            if alive.strong_count() == 0 || all.len() >= LIMIT {
                break;
            }
            let Ok(meta) = item.metadata() else {
                continue;
            };
            let descend = meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0;
            let Some(row) = Entry::read(item.path(), meta) else {
                continue;
            };
            if recursive
                && descend
                && !row.offline
                && row.kind == Kind::Folder
                && !matches!(
                    row.name.as_str(),
                    "node_modules" | "target" | "__pycache__" | ".git" | ".venv"
                )
            {
                queue.push_back(row.path.clone());
            }
            all.push(row);
            if recursive && last.elapsed().as_millis() >= 32 {
                progress(&all);
                last = std::time::Instant::now();
            }
        }
    }
    all
}

#[derive(Default)]
struct Query {
    text: String,
    filter: usize,
    folder: Option<PathBuf>,
    generation: usize,
}

fn search(rows: &[Entry], q: &Query, matcher: &mut Matcher) -> Vec<Entry> {
    let pattern = Pattern::new(
        q.text.trim(),
        CaseMatching::Ignore,
        Normalization::Smart,
        AtomKind::Fuzzy,
    );
    let mut buf = Vec::new();
    let mut ranks = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        if q.filter != 0 && row.kind as usize + 1 != q.filter {
            continue;
        }
        if let Some(score) = pattern.score(Utf32Str::new(&row.name, &mut buf), matcher) {
            ranks.push((Reverse(score), Reverse(row.modified), i));
        }
    }
    if ranks.len() > MAX_RESULTS {
        ranks.select_nth_unstable(MAX_RESULTS);
        ranks.truncate(MAX_RESULTS);
    }
    ranks.sort_unstable();
    ranks.into_iter().map(|(_, _, i)| rows[i].clone()).collect()
}

pub struct Bitmap(pub isize);
impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            DeleteObject(self.0 as _);
        }
    }
}
pub enum Preview {
    Image(Bitmap),
    Text(String),
    Unavailable,
}

fn wide(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}

fn preview(entry: &Entry) -> Preview {
    if entry.offline {
        return Preview::Unavailable;
    }
    if entry.kind == Kind::Image {
        unsafe {
            let path = wide(&entry.path);
            if let Ok(factory) =
                SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None)
                    .and_then(|item| item.cast::<IShellItemImageFactory>())
                && let Ok(bitmap) =
                    factory.GetImage(SIZE { cx: 720, cy: 480 }, SIIGBF_THUMBNAILONLY)
            {
                return Preview::Image(Bitmap(bitmap.0 as isize));
            }
        }
    } else if let Some(ext) = entry.path.extension().and_then(|s| s.to_str())
        && matches!(
            ext.to_ascii_lowercase().as_str(),
            "txt"
                | "md"
                | "csv"
                | "log"
                | "json"
                | "rs"
                | "toml"
                | "ini"
                | "xml"
                | "html"
                | "css"
                | "js"
                | "ts"
                | "py"
        )
        && let Ok(file) = fs::File::open(&entry.path)
    {
        let mut bytes = Vec::new();
        if file.take(4096).read_to_end(&mut bytes).is_ok() && !bytes.contains(&0) {
            return Preview::Text(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    Preview::Unavailable
}

pub struct Browser {
    pub rows: Vec<Entry>,
    pub preview: Option<Preview>,
    pub filter: usize,
    pub folders: Vec<PathBuf>,
    pub pending: bool,
    pub limited: bool,
    generation: usize,
    selected: Option<PathBuf>,
    queries: mpsc::Sender<Query>,
    results: mpsc::Receiver<(usize, Vec<Entry>, bool)>,
    requests: mpsc::Sender<Entry>,
    images: mpsc::Receiver<(PathBuf, Preview)>,
    _alive: Arc<()>,
}

impl Browser {
    pub fn new(window: HWND) -> Self {
        let (queries, rx) = mpsc::channel::<Query>();
        let (tx, results) = mpsc::channel();
        let (requests, jobs) = mpsc::channel::<Entry>();
        let (ready, images) = mpsc::channel();
        let token = Arc::new(());
        let alive = Arc::downgrade(&token);
        let hwnd = window as isize;
        std::thread::spawn(move || unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let mut matcher = Matcher::default();
            let mut folder = None;
            let mut contents = Vec::new();
            let mut send = |q: &Query, index: &[Entry]| {
                let entries = if let Some(path) = &q.folder {
                    if folder.as_ref() != Some(path) {
                        contents = scan(vec![path.clone()], false, &alive, |_| {});
                        folder = Some(path.clone());
                    }
                    &contents
                } else {
                    index
                };
                let hits = search(entries, q, &mut matcher);
                if tx
                    .send((q.generation, hits, entries.len() >= LIMIT))
                    .is_ok()
                {
                    PostMessageW(hwnd as HWND, RESULTS, 0, 0);
                }
            };
            // Answer new queries while the breadth-first scan is still running.
            let mut active = None;
            let index = scan(roots(), true, &alive, |partial| {
                if let Some(q) = rx.try_iter().last() {
                    send(&q, partial);
                    active = Some(q);
                }
            });
            if let Some(q) = rx.try_iter().last().or(active)
                && alive.strong_count() != 0
            {
                send(&q, &index);
            }
            while let Ok(first) = rx.recv() {
                send(&rx.try_iter().last().unwrap_or(first), &index);
            }
            if com {
                CoUninitialize();
            }
        });
        std::thread::spawn(move || unsafe {
            let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            while let Ok(first) = jobs.recv() {
                let item = jobs.try_iter().last().unwrap_or(first);
                let result = preview(&item);
                if ready.send((item.path, result)).is_err() {
                    break;
                }
                PostMessageW(hwnd as HWND, PREVIEW, 0, 0);
            }
            if com {
                CoUninitialize();
            }
        });
        Self {
            rows: vec![],
            preview: None,
            filter: 0,
            folders: vec![],
            pending: false,
            limited: false,
            generation: 0,
            selected: None,
            queries,
            results,
            requests,
            images,
            _alive: token,
        }
    }
    pub fn query(&mut self, text: String) {
        self.generation += 1;
        self.pending = true;
        let _ = self.queries.send(Query {
            text,
            filter: self.filter,
            folder: self.folders.last().cloned(),
            generation: self.generation,
        });
    }
    pub fn receive(&mut self) -> bool {
        let Some((generation, hits, limited)) = self.results.try_iter().last() else {
            return false;
        };
        if generation != self.generation {
            return false;
        }
        if !self.pending && hits == self.rows && self.limited == limited {
            return false;
        }
        self.rows = hits;
        self.limited = limited;
        self.pending = false;
        true
    }
    pub fn select(&mut self, index: usize) {
        let selected = self.rows.get(index);
        let path = selected.map(|r| r.path.clone());
        if self.selected == path {
            return;
        }
        self.selected = path;
        self.preview = None;
        if let Some(row) = selected {
            let _ = self.requests.send(row.clone());
        }
    }
    pub fn receive_preview(&mut self) -> bool {
        let Some((path, p)) = self.images.try_iter().last() else {
            return false;
        };
        if Some(&path) != self.selected.as_ref() {
            return false;
        }
        self.preview = Some(p);
        true
    }
}

pub fn open(path: &Path, reveal: bool) -> bool {
    let path = wide(path);
    unsafe {
        if reveal {
            let id = shell::ILCreateFromPathW(path.as_ptr());
            if id.is_null() {
                return false;
            }
            let ok = shell::SHOpenFolderAndSelectItems(id, 0, null(), 0) >= 0;
            shell::ILFree(id);
            ok
        } else {
            shell::ShellExecuteW(
                null_mut(),
                windows_sys::core::w!("open"),
                path.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            ) as isize
                > 32
        }
    }
}

use crate::{App, FOOT, HEIGHT, Mode, TOP, WIDTH};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
pub const DIVIDER: i32 = 310;

impl App {
    pub fn file_results(&self) {
        let mut browser = self.browser.borrow_mut();
        let Some(files) = browser.as_mut() else {
            return;
        };
        let preserve = !files.pending && self.selection() != 0;
        if !files.receive() {
            return;
        }
        let index = files
            .selected
            .as_ref()
            .filter(|_| preserve)
            .and_then(|path| files.rows.iter().position(|r| r.path == *path))
            .unwrap_or(0);
        files.select(index);
        let count = files.rows.len();
        drop(browser);
        self.populate(count, (count > 0).then_some(index), !preserve);
        unsafe {
            windows_sys::Win32::Graphics::Gdi::InvalidateRect(self.list, null(), 1);
        }
        self.invalidate_panel(crate::BANNER, HEIGHT);
    }

    pub fn file_selection(&self) {
        let i = self.selection();
        if let Some(files) = self.browser.borrow_mut().as_mut() {
            files.select(i);
            self.invalidate_area(DIVIDER, crate::BANNER, WIDTH, FOOT);
        }
    }

    pub fn open_files(&self, query: &str) {
        self.switch(Mode::Files);
        if !query.is_empty() {
            self.set_query(query);
        }
    }

    fn reset_filter(&self) {
        self.changing.set(true);
        unsafe {
            SetWindowTextW(self.edit, windows_sys::core::w!(""));
            SetFocus(self.edit);
        }
        self.changing.set(false);
        self.update(false, true);
    }

    pub fn filter_menu(&self) {
        unsafe {
            let menu = CreatePopupMenu();
            let filter = self.browser.borrow().as_ref().map_or(0, |f| f.filter);
            for (i, name) in FILTERS.iter().enumerate() {
                let wide: Vec<_> = name.encode_utf16().chain([0]).collect();
                AppendMenuW(
                    menu,
                    if filter == i { MF_CHECKED } else { MF_STRING },
                    i + 1,
                    wide.as_ptr(),
                );
            }
            let mut r = windows_sys::Win32::Foundation::RECT::default();
            GetWindowRect(self.window, &mut r);
            let anchor = (
                r.left + self.view.borrow().px(474),
                r.top + self.view.borrow().px(52),
            );
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD,
                anchor.0,
                anchor.1,
                0,
                self.window,
                null(),
            );
            DestroyMenu(menu);
            if id > 0 {
                if let Some(files) = self.browser.borrow_mut().as_mut() {
                    files.filter = id as usize - 1;
                }
                self.update(false, true);
                self.invalidate_panel(0, TOP);
            }
        }
    }

    pub fn cycle_filter(&self) {
        if let Some(files) = self.browser.borrow_mut().as_mut() {
            files.filter = (files.filter + 1) % FILTERS.len();
        }
        self.update(false, true);
        self.invalidate_panel(0, TOP);
    }

    pub fn file_action(&self, action: usize) {
        if action == 4 {
            let query = crate::library::encode_query(&self.query_text());
            self.launch(|| crate::apps::open_uri(&format!("search-ms:query={query}")));
            return;
        }
        let i = self.selection();
        let mut browser = self.browser.borrow_mut();
        let Some(files) = browser.as_mut() else {
            return;
        };
        if files.pending {
            return;
        }
        let Some(row) = files.rows.get(i) else {
            return;
        };
        let path = row.path.clone();
        if action == 1 && row.kind == Kind::Folder {
            files.folders.push(path);
            files.filter = 0;
            drop(browser);
            self.reset_filter();
            self.invalidate_panel(0, TOP);
            return;
        }
        drop(browser);
        match action {
            1 | 2 => self.launch(|| open(&path, action == 2)),
            3 => self.copy(&path.to_string_lossy()),
            _ => {}
        }
    }

    pub fn file_menu(&self) {
        unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, 1, windows_sys::core::w!("Open\tEnter"));
            AppendMenuW(
                menu,
                MF_STRING,
                2,
                windows_sys::core::w!("Show in Explorer\tCtrl+Enter"),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                3,
                windows_sys::core::w!("Copy path\tCtrl+Shift+C"),
            );
            AppendMenuW(
                menu,
                MF_STRING,
                4,
                windows_sys::core::w!("Search with Windows\tF3"),
            );
            let mut r = windows_sys::Win32::Foundation::RECT::default();
            GetWindowRect(self.window, &mut r);
            let bottom = r.bottom - self.view.borrow().px(48);
            let action = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_BOTTOMALIGN,
                r.right - 16,
                bottom,
                0,
                self.window,
                null(),
            );
            DestroyMenu(menu);
            self.file_action(action as usize);
        }
    }

    pub fn file_key(&self, key: u16, repeat: bool) -> bool {
        let held = |key: u16| unsafe { GetKeyState(key as i32) < 0 };
        match key {
            VK_TAB => {
                if !repeat {
                    self.cycle_filter()
                }
            }
            VK_RETURN => {
                if !repeat {
                    self.file_action(if held(VK_CONTROL) { 2 } else { 1 });
                }
            }
            VK_C if held(VK_CONTROL) && held(VK_SHIFT) => {
                if !repeat {
                    self.file_action(3);
                }
            }
            VK_K if held(VK_CONTROL) => {
                if !repeat {
                    self.file_menu();
                }
            }
            VK_BACK if unsafe { GetWindowTextLengthW(self.edit) } == 0 => {
                if !repeat {
                    let popped = self
                        .browser
                        .borrow_mut()
                        .as_mut()
                        .and_then(|f| f.folders.pop());
                    if popped.is_some() {
                        self.reset_filter();
                    } else {
                        self.back();
                    }
                }
            }
            VK_F3 => {
                if !repeat {
                    self.file_action(4);
                }
            }
            VK_F5 => {
                if !repeat {
                    self.open_files("");
                }
            }
            _ => return false,
        }
        true
    }
}
#[test]
fn file_filter_and_recent_limit() {
    let rows: Vec<_> = (0..300)
        .map(|n| Entry {
            name: format!("File {n}"),
            path: PathBuf::new(),
            modified: n,
            kind: if n == 3 { Kind::Image } else { Kind::Document },
            offline: false,
            size: 0,
        })
        .collect();
    let mut matcher = Matcher::default();
    let mut q = Query::default();
    let recent = search(&rows, &q, &mut matcher);
    assert_eq!(recent.len(), MAX_RESULTS);
    assert_eq!(recent[0].modified, 299);
    assert_eq!(recent.last().unwrap().modified, 50);
    q.filter = 1;
    q.text = "fl3".into();
    let hits = search(&rows, &q, &mut matcher);
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].name, "File 3");
}
