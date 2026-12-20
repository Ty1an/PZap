use crate::{App, COUNT, FOOT, HEIGHT, Mode, ROW, TOP};
use std::ptr::null;
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{Endpoints::IAudioEndpointVolume, *},
        System::Com::{
            StructuredStorage::{PropVariantClear, PropVariantToString},
            *,
        },
    },
    core::{Interface, PWSTR, Result},
};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::*,
    WindowsAndMessaging::{DestroyIcon, HICON, PrivateExtractIconsW},
};

#[derive(Default)]
pub struct AppIcon(pub HICON);

impl Drop for AppIcon {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DestroyIcon(self.0);
            }
        }
    }
}

enum Control {
    Device(IAudioEndpointVolume),
    Session(ISimpleAudioVolume),
}

pub struct Channel {
    pub name: String,
    pub detail: String,
    pub level: u8,
    pub muted: bool,
    pub icon: AppIcon,
    control: Control,
}

impl Channel {
    pub fn is_output(&self) -> bool {
        matches!(self.control, Control::Device(_))
    }

    fn new(name: String, detail: String, control: Control) -> Result<Self> {
        let mut row = Self {
            name,
            detail,
            control,
            icon: AppIcon::default(),
            level: 0,
            muted: false,
        };
        row.refresh()?;
        Ok(row)
    }

    pub fn refresh(&mut self) -> Result<()> {
        let (level, mute) = unsafe {
            match &self.control {
                Control::Device(v) => (v.GetMasterVolumeLevelScalar()?, v.GetMute()?),
                Control::Session(v) => (v.GetMasterVolume()?, v.GetMute()?),
            }
        };
        self.level = (level * 100.0).round() as u8;
        self.muted = mute.as_bool();
        Ok(())
    }

    pub fn set_level(&mut self, percent: i32) -> Result<()> {
        let level = percent.clamp(0, 100) as f32 / 100.0;
        unsafe {
            match &self.control {
                Control::Device(v) => v.SetMasterVolumeLevelScalar(level, null())?,
                Control::Session(v) => v.SetMasterVolume(level, null())?,
            }
        }
        self.refresh()
    }

    pub fn toggle_mute(&mut self) -> Result<()> {
        unsafe {
            match &self.control {
                Control::Device(v) => v.SetMute(!self.muted, null())?,
                Control::Session(v) => v.SetMute(!self.muted, null())?,
            }
        }
        self.refresh()
    }
}

fn take_string(value: PWSTR) -> String {
    unsafe {
        let text = value.to_string().unwrap_or_default();
        CoTaskMemFree(Some(value.0.cast()));
        text
    }
}

fn device_name(device: &IMMDevice) -> Result<String> {
    unsafe {
        let props = device.OpenPropertyStore(STGM_READ)?;
        let mut value = props.GetValue(&PKEY_Device_FriendlyName)?;
        let mut buffer = [0; 512];
        let result = PropVariantToString(&value, &mut buffer);
        let _ = PropVariantClear(&mut value);
        result?;
        let end = buffer.iter().position(|c| *c == 0).unwrap_or(buffer.len());
        Ok(String::from_utf16_lossy(&buffer[..end]))
    }
}

// A program's display name can differ substantially from its executable stem.
fn product_name(path: &[u16]) -> Option<String> {
    use std::ptr::null_mut;
    use windows_sys::{Win32::Storage::FileSystem::*, core::w};
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        if size == 0 || size > 1024 * 1024 {
            return None;
        }
        let mut resource = vec![0u32; (size as usize).div_ceil(4)];
        let data = resource.as_mut_ptr().cast();
        if GetFileVersionInfoW(path.as_ptr(), 0, size, data) == 0 {
            return None;
        }
        let mut ptr = null_mut();
        let mut len = 0;
        if VerQueryValueW(data, w!("\\VarFileInfo\\Translation"), &mut ptr, &mut len) == 0
            || len < 4
        {
            return None;
        }
        let pair = std::slice::from_raw_parts(ptr.cast::<u16>(), 2);
        let field: Vec<u16> = format!(
            "\\StringFileInfo\\{:04x}{:04x}\\ProductName\0",
            pair[0], pair[1]
        )
        .encode_utf16()
        .collect();
        if VerQueryValueW(data, field.as_ptr(), &mut ptr, &mut len) == 0 || len < 2 {
            return None;
        }
        let value = std::slice::from_raw_parts(ptr.cast::<u16>(), len as usize - 1);
        let name = String::from_utf16_lossy(value);
        (!name.trim().is_empty()).then_some(name)
    }
}

fn app_info(pid: u32) -> Option<(String, AppIcon)> {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Threading::*};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut path = [0; 1024];
        let mut size = path.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        let mut icon = AppIcon::default();
        // Skip remote executable paths so the mixer never waits on a network icon.
        if path[1] == b':' as u16 && (size as usize) < path.len() {
            PrivateExtractIconsW(
                path.as_ptr(),
                0,
                48,
                48,
                &mut icon.0,
                std::ptr::null_mut(),
                1,
                0,
            );
            if let Some(name) = product_name(&path) {
                return Some((name, icon));
            }
        }
        let path = String::from_utf16_lossy(&path[..size as usize]);
        let name = std::path::Path::new(&path)
            .file_stem()?
            .to_string_lossy()
            .into_owned();
        Some((name, icon))
    }
}

fn session(control: IAudioSessionControl, output: &str) -> Result<Option<Channel>> {
    unsafe {
        if control.GetState()? == AudioSessionStateExpired {
            return Ok(None);
        }
        let info: IAudioSessionControl2 = control.cast()?;
        let (name, icon) = if info.IsSystemSoundsSession().0 == 0 {
            ("System sounds".to_owned(), AppIcon::default())
        } else {
            let pid = info.GetProcessId()?;
            let label = info.GetDisplayName().map(take_string).unwrap_or_default();
            let (name, icon) =
                app_info(pid).unwrap_or_else(|| (format!("App {pid}"), AppIcon::default()));
            if !label.is_empty() && !label.starts_with('@') {
                (label, icon)
            } else {
                (name, icon)
            }
        };
        let mut channel = Channel::new(name, output.to_owned(), Control::Session(control.cast()?))?;
        channel.icon = icon;
        Ok(Some(channel))
    }
}

pub fn channels() -> Result<Vec<Channel>> {
    unsafe {
        let audio: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let devices = audio.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        let default = audio
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .and_then(|d| d.GetId())
            .map(take_string)
            .ok();
        let mut groups = Vec::new();
        for i in 0..devices.GetCount()? {
            let Ok(device) = devices.Item(i) else {
                continue;
            };
            let primary = default.is_some() && device.GetId().map(take_string).ok() == default;
            let name = device_name(&device).unwrap_or_else(|_| format!("Output {}", i + 1));
            let mut rows = Vec::new();
            let detail = if primary {
                "Default output"
            } else {
                "Output device"
            };
            if let Ok(volume) = device.Activate(CLSCTX_ALL, None)
                && let Ok(row) = Channel::new(name.clone(), detail.into(), Control::Device(volume))
            {
                rows.push(row);
            }
            if let Ok(sessions) = device
                .Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)
                .and_then(|m| m.GetSessionEnumerator())
            {
                for n in 0..sessions.GetCount().unwrap_or(0) {
                    if let Ok(Some(row)) = sessions.GetSession(n).and_then(|s| session(s, &name)) {
                        rows.push(row);
                    }
                }
            }
            groups.push((!primary, rows));
        }
        groups.sort_by_key(|(secondary, _)| *secondary);
        Ok(groups.into_iter().flat_map(|(_, rows)| rows).collect())
    }
}

pub const START: i32 = 286;
pub const END: i32 = 535;
pub const MUTE_X: i32 = 636;

pub fn thumb(level: u8) -> i32 {
    START + (END - START) * level as i32 / 100
}

#[derive(Default)]
pub struct Mixer {
    pub rows: Vec<Channel>,
    pub selected: usize,
    pub dragging: bool,
}

impl Mixer {
    pub fn top(&self) -> usize {
        self.selected / COUNT as usize * COUNT as usize
    }

    pub fn visible(&self) -> std::ops::Range<usize> {
        self.top()..(self.top() + COUNT as usize).min(self.rows.len())
    }
}

fn percent(x: i32, start: i32, end: i32) -> i32 {
    ((x.clamp(start, end) - start) * 100 + (end - start) / 2) / (end - start)
}

impl App {
    fn redraw_channel(&self, i: usize) {
        let y = TOP + (i % COUNT as usize) as i32 * ROW;
        self.invalidate_panel(y, y + ROW);
    }

    fn redraw_level(&self, i: usize, old: (u8, bool), row: &Channel) {
        if old != (row.level, row.muted) {
            self.redraw_channel(i);
        }
    }

    pub fn poll_volume(&self) {
        let mut mix = self.mixer.borrow_mut();
        if mix.dragging {
            return;
        }
        for i in mix.visible() {
            let row = &mut mix.rows[i];
            let old = (row.level, row.muted);
            if row.refresh().is_ok() {
                self.redraw_level(i, old, row);
            }
        }
    }

    fn select_channel(&self, target: usize) {
        let mut mix = self.mixer.borrow_mut();
        let old = mix.selected;
        let top = mix.top();
        mix.selected = target.min(mix.rows.len().saturating_sub(1));
        if top != mix.top() {
            self.invalidate_panel(crate::BANNER, FOOT);
        } else if old != mix.selected {
            self.redraw_channel(old);
            self.redraw_channel(mix.selected);
        }
    }

    fn adjust(&self, change: impl FnOnce(&mut Channel) -> Result<()>) {
        let mut mix = self.mixer.borrow_mut();
        let index = mix.selected;
        if let Some(row) = mix.rows.get_mut(index) {
            let old = (row.level, row.muted);
            let status = if change(row).is_err() {
                "Control unavailable. Press F5 to refresh."
            } else {
                ""
            };
            if self.status.replace(status) != status {
                self.invalidate_panel(FOOT, HEIGHT);
            }
            self.redraw_level(index, old, row);
        }
    }

    pub fn volume_key(&self, key: u16, repeat: bool) {
        if self.mixer.borrow().dragging {
            return;
        }
        let index = self.mixer.borrow().selected;
        match key {
            VK_ESCAPE | VK_BACK if !repeat => self.back(),
            VK_UP => self.select_channel(index.saturating_sub(1)),
            VK_DOWN => self.select_channel(index + 1),
            VK_PRIOR => self.select_channel(index.saturating_sub(COUNT as usize)),
            VK_NEXT => self.select_channel(index + COUNT as usize),
            VK_LEFT | VK_RIGHT => self.adjust(|row| {
                row.set_level(row.level as i32 + if key == VK_LEFT { -2 } else { 2 })
            }),
            VK_SPACE | VK_M if !repeat => self.adjust(Channel::toggle_mute),
            VK_F5 if !repeat => self.switch(Mode::Volume),
            _ => {}
        }
    }

    pub fn volume_pointer(&self, x: i32, y: i32, down: bool) {
        let px = |v| self.view.borrow().px(v);
        let (left, right) = (px(START), px(END));
        if down {
            if !(px(TOP)..px(TOP + COUNT * ROW)).contains(&y) {
                return;
            }
            let i = self.mixer.borrow().top() + ((y - px(TOP)) / px(ROW)) as usize;
            if !self.mixer.borrow().visible().contains(&i) {
                return;
            }
            self.select_channel(i);
            if (x - px(MUTE_X)).abs() <= px(20) {
                self.adjust(Channel::toggle_mute);
                return;
            }
            if !(left - px(6)..=right + px(6)).contains(&x) {
                return;
            }
            unsafe {
                SetCapture(self.window);
            }
            self.mixer.borrow_mut().dragging = true;
        }
        let level = percent(x, left, right);
        self.adjust(|row| {
            if row.level as i32 == level {
                Ok(())
            } else {
                row.set_level(level)
            }
        });
    }
}

#[test]
fn slider_clamps_even_when_dragged_outside_the_window() {
    assert_eq!(percent(-20, START, END), 0);
    assert_eq!(percent((START + END) / 2, START, END), 50);
    assert_eq!(percent(crate::WIDTH, START, END), 100);
}
