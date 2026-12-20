use std::ptr::{null, null_mut};
use windows_sys::{
    Win32::{
        Foundation::HANDLE,
        Graphics::{Gdi::*, GdiPlus::*},
    },
    core::w,
};

pub type Font = *mut GpFont;

struct Family {
    collection: *mut GpFontCollection,
    face: *mut GpFontFamily,
}

impl Family {
    fn load(bytes: &'static [u8], fallback: *const u16) -> Self {
        let mut collection = null_mut();
        let mut face = null_mut();
        unsafe {
            if !bytes.is_empty()
                && GdipNewPrivateFontCollection(&mut collection) == Ok
                && GdipPrivateAddMemoryFont(collection, bytes.as_ptr().cast(), bytes.len() as i32)
                    == Ok
            {
                let mut count = 0;
                GdipGetFontCollectionFamilyList(collection, 1, &mut face, &mut count);
            }
            if face.is_null() {
                if !collection.is_null() {
                    GdipDeletePrivateFontCollection(&mut collection);
                    collection = null_mut();
                }
                GdipCreateFontFamilyFromName(fallback, null_mut(), &mut face);
            }
        }
        Self { collection, face }
    }

    fn at(&self, size: f32) -> Font {
        let mut font = null_mut();
        unsafe {
            GdipCreateFont(self.face, size, FontStyleRegular, UnitPixel, &mut font);
        }
        font
    }
}

impl Drop for Family {
    fn drop(&mut self) {
        unsafe {
            // FamilyList borrows from the collection. Only system faces are owned here.
            if !self.collection.is_null() {
                GdipDeletePrivateFontCollection(&mut self.collection);
            } else if !self.face.is_null() {
                GdipDeleteFontFamily(self.face);
            }
        }
    }
}

// Private GDI+ families for the canvas and a process-local font for the native edit control.
pub struct Fonts {
    regular: Family,
    medium: Family,
    symbols: Family,
    emoji: Family,
    edit: HANDLE,
}

impl Default for Fonts {
    fn default() -> Self {
        let regular = include_bytes!("../assets/inter/Inter-Regular.ttf");
        let medium = include_bytes!("../assets/inter/Inter-Medium.ttf");
        let mut count = 0u32;
        Self {
            regular: Family::load(regular, w!("Segoe UI")),
            medium: Family::load(medium, w!("Segoe UI Semibold")),
            emoji: Family::load(&[], w!("Segoe UI Emoji")),
            symbols: Family::load(&[], w!("Segoe MDL2 Assets")),
            edit: unsafe {
                AddFontMemResourceEx(
                    regular.as_ptr().cast(),
                    regular.len() as u32,
                    null(),
                    &raw mut count,
                )
            },
        }
    }
}

impl Fonts {
    pub fn text(&self, size: f32) -> Font {
        self.regular.at(size)
    }
    pub fn medium(&self, size: f32) -> Font {
        self.medium.at(size)
    }
    pub fn symbols(&self, size: f32) -> Font {
        self.symbols.at(size)
    }
    pub fn emoji(&self, size: f32) -> Font {
        self.emoji.at(size)
    }
    pub fn edit(&self, height: i32) -> HFONT {
        unsafe {
            CreateFontW(
                -height,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                if self.edit.is_null() {
                    w!("Segoe UI")
                } else {
                    w!("Inter")
                },
            )
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        if !self.edit.is_null() {
            unsafe {
                RemoveFontMemResourceEx(self.edit);
            }
        }
    }
}
#[test]
fn private_fonts_survive_cleanup() {
    unsafe {
        let mut token = 0;
        let options = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        assert_eq!(GdiplusStartup(&mut token, &options, null_mut()), Ok);
        {
            let fonts = Fonts::default();
            for font in [
                fonts.text(14.0),
                fonts.medium(16.0),
                fonts.symbols(18.0),
                fonts.emoji(21.0),
            ] {
                assert!(!font.is_null());
                GdipDeleteFont(font);
            }
        }
        GdiplusShutdown(token);
    }
}
