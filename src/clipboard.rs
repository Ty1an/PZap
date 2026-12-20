use std::sync::{Arc, OnceLock};
use windows::{ApplicationModel::DataTransfer::*, Win32::System::Com::*, core::Result};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

pub const READY: u32 = WM_APP + 7;
pub type History = Arc<OnceLock<Vec<Clip>>>;

pub struct Clip {
    pub label: String,
    pub item: ClipboardHistoryItem,
}

fn read() -> Result<Vec<Clip>> {
    let history = Clipboard::GetHistoryItemsAsync()?.join()?;
    if history.Status()? != ClipboardHistoryItemsResultStatus::Success {
        return Ok(Vec::new());
    }
    let items = history.Items()?;
    let text = StandardDataFormats::Text()?;
    let bitmap = StandardDataFormats::Bitmap()?;
    let mut clips = vec![];
    for i in 0..items.Size()? {
        let item = items.GetAt(i)?;
        let Ok(content) = item.Content() else {
            continue;
        };
        let label = if content.Contains(&text)? {
            let Ok(value) = content.GetTextAsync().and_then(|op| op.join()) else {
                continue;
            };
            String::from_utf16_lossy(&value[..value.len().min(512)])
                .replace(['\n', '\r', '\t'], " ")
        } else if content.Contains(&bitmap)? {
            format!("Image · Entry {}", i + 1)
        } else {
            format!("Clipboard item {}", i + 1)
        };
        clips.push(Clip { label, item });
    }
    Ok(clips)
}

// One request per explicit visit. Dropping the last reader also discards late results.
pub fn load(window: HWND) -> History {
    let state = History::default();
    let reader = Arc::downgrade(&state);
    let hwnd = window as usize;
    std::thread::spawn(move || unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let clips = read().unwrap_or_default();
        if let Some(state) = reader.upgrade() {
            let _ = state.set(clips);
            PostMessageW(hwnd as HWND, READY, 0, 0);
        }
        if com {
            CoUninitialize();
        }
    });
    state
}

pub fn restore(item: &ClipboardHistoryItem) -> bool {
    Clipboard::SetHistoryItemAsContent(item) == Ok(SetHistoryItemAsContentStatus::Success)
}
