//! Finding installed fonts on Windows, through DirectWrite: the counterpart
//! of [`fontconfig`](super) on Linux, with the same interface.
//!
//! DirectWrite answers from its own cache, so opening a [`Session`] costs
//! little. As with fontconfig, one is open only while fonts are looked up.
//!
//! A font request may be a list (`"Inter, Noto Sans, sans-serif"`) or carry
//! fontconfig properties (`"Fira Sans:style=Book"`). The list works as it does
//! on Linux; properties are ignored.

#![allow(unsafe_code)]

use std::ffi::{OsString, c_void};
use std::os::windows::ffi::OsStringExt as _;
use std::path::PathBuf;

use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_SIMULATIONS_BOLD, DWRITE_FONT_SIMULATIONS_NONE,
    DWRITE_FONT_SIMULATIONS_OBLIQUE, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_ITALIC,
    DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWriteCreateFactory, IDWriteFactory, IDWriteFont,
    IDWriteFont1, IDWriteFontCollection, IDWriteFontFamily, IDWriteLocalFontFileLoader,
    IDWriteLocalizedStrings,
};
use windows::core::{HSTRING, Interface as _};

use super::{ListedFamily, Match, is_generic_family};

/// What each generic family means on Windows: the first installed one is used.
fn generic(family: &str) -> &'static [&'static str] {
    match family.to_ascii_lowercase().as_str() {
        // Not Georgia: its digits have different heights, like small letters.
        "serif" | "ui-serif" => &["Cambria", "Times New Roman"],
        "monospace" | "mono" | "ui-monospace" => &["Cascadia Mono", "Consolas", "Courier New"],
        "cursive" => &["Segoe Script", "Comic Sans MS"],
        "fantasy" => &["Impact"],
        "emoji" => &["Segoe UI Emoji"],
        "math" => &["Cambria Math"],
        _ => &["Segoe UI", "Arial"],
    }
}

/// Where to look first for a character the wanted font lacks: Windows' own
/// fonts for the scripts of the world. Every other font comes after them.
const FALLBACKS: [&str; 12] = [
    "Segoe UI",
    "Segoe UI Symbol",
    "Segoe UI Historic",
    "Nirmala UI",
    "Leelawadee UI",
    "Yu Gothic UI",
    "Microsoft YaHei UI",
    "Microsoft JhengHei UI",
    "Malgun Gothic",
    "Ebrima",
    "Gadugi",
    "Cambria Math",
];

/// The installed fonts.
pub(crate) struct Session {
    fonts: IDWriteFontCollection,
}

// SAFETY: DirectWrite objects made by the shared factory are free-threaded
// (documented: "DirectWrite objects are thread safe").
unsafe impl Send for Session {}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("directwrite::Session")
    }
}

impl Session {
    /// The system's font collection, or `None` if DirectWrite has none.
    pub(crate) fn open() -> Option<Self> {
        // SAFETY: plain calls without preconditions; every result is checked.
        let opened = unsafe {
            DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED).and_then(|factory| {
                let mut fonts = None;
                factory.GetSystemFontCollection(&mut fonts, false).map(|()| fonts)
            })
        };
        match opened {
            Ok(fonts) => fonts.map(|fonts| Self { fonts }),
            Err(e) => {
                tracing::info!("DirectWrite not available ({e}); using the bundled font only");
                None
            }
        }
    }

    /// The best font for a family list, a CSS weight and slant, optionally
    /// required to contain `ch`. When nothing in the list is installed (or has
    /// the character), another font is chosen, as fontconfig does. Windows'
    /// fonts all have outlines, so `_outline` always holds.
    pub(crate) fn find(
        &self,
        family: &str,
        weight: u16,
        italic: bool,
        ch: Option<char>,
        _outline: bool,
    ) -> Option<Match> {
        let list = family.split(':').next().unwrap_or(family);
        let wanted = list
            .split(',')
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .flat_map(|f| if is_generic_family(f) { generic(f).to_vec() } else { vec![f] });
        let named = wanted.chain(FALLBACKS).filter_map(|name| self.family(name));
        // The other families only matter for a character no usual font has.
        // SAFETY: no preconditions.
        let count = if ch.is_some() { unsafe { self.fonts.GetFontFamilyCount() } } else { 0 };
        // SAFETY: `i` is below the count.
        let others = (0..count).filter_map(|i| unsafe { self.fonts.GetFontFamily(i) }.ok());
        named.chain(others).find_map(|family| face(&family, weight, italic, ch))
    }

    fn family(&self, name: &str) -> Option<IDWriteFontFamily> {
        let mut index = 0;
        let mut exists = Default::default();
        // SAFETY: the string is NUL-terminated and both results are written
        // to live variables; the index is only used when it was found.
        unsafe {
            self.fonts.FindFamilyName(&HSTRING::from(name), &mut index, &mut exists).ok()?;
            if exists.as_bool() { self.fonts.GetFontFamily(index).ok() } else { None }
        }
    }

    /// Every font family installed, sorted by name.
    pub(crate) fn list(&self) -> Vec<ListedFamily> {
        // SAFETY: no preconditions; the indices below stay under the count.
        let count = unsafe { self.fonts.GetFontFamilyCount() };
        let mut out: Vec<ListedFamily> = (0..count)
            .filter_map(|i| {
                // SAFETY: `i` is below the count.
                let family = unsafe { self.fonts.GetFontFamily(i) }.ok()?;
                listed(&family)
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }
}

/// The face of `family` closest to `weight` and `italic`, if its file can be
/// read and it has `ch`.
fn face(family: &IDWriteFontFamily, weight: u16, italic: bool, ch: Option<char>) -> Option<Match> {
    let style = if italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
    // SAFETY: plain calls on a live object; every result is checked.
    let font = unsafe {
        let weight = DWRITE_FONT_WEIGHT(i32::from(weight));
        family.GetFirstMatchingFont(weight, DWRITE_FONT_STRETCH_NORMAL, style).ok()?
    };
    if let Some(ch) = ch {
        // SAFETY: as above.
        let has = unsafe { font.HasCharacter(u32::from(ch)) };
        if !has.is_ok_and(|b| b.as_bool()) {
            return None;
        }
    }
    // SAFETY: as above.
    let made_up = unsafe { font.GetSimulations() };
    let (path, index) = file(&font)?;
    Some(Match {
        path,
        index,
        family: name(family)?,
        embolden: made_up.0 & DWRITE_FONT_SIMULATIONS_BOLD.0 != 0,
        fake_italic: made_up.0 & DWRITE_FONT_SIMULATIONS_OBLIQUE.0 != 0,
    })
}

/// The file a font is in, and which face of it.
fn file(font: &IDWriteFont) -> Option<(PathBuf, u32)> {
    let mut key: *mut c_void = std::ptr::null_mut();
    let mut key_size = 0;
    // SAFETY: a face is asked for exactly one file, which `file` has room
    // for. `key` belongs to `file` and is used while `file` lives. The path
    // buffer has the length asked for, plus the final NUL.
    unsafe {
        let face = font.CreateFontFace().ok()?;
        let mut file = None;
        face.GetFiles(&mut 1, Some(&mut file)).ok()?;
        let file = file?;
        file.GetReferenceKey(&mut key, &mut key_size).ok()?;
        let loader: IDWriteLocalFontFileLoader = file.GetLoader().ok()?.cast().ok()?;
        let len = loader.GetFilePathLengthFromKey(key, key_size).ok()?;
        let mut path = vec![0u16; len as usize + 1];
        loader.GetFilePathFromKey(key, key_size, &mut path).ok()?;
        path.pop();
        Some((PathBuf::from(OsString::from_wide(&path)), face.GetIndex()))
    }
}

/// A family's English name, else its first one.
fn name(family: &IDWriteFontFamily) -> Option<String> {
    // SAFETY: a plain call on a live object.
    localized(&unsafe { family.GetFamilyNames() }.ok()?)
}

fn localized(names: &IDWriteLocalizedStrings) -> Option<String> {
    let mut index = 0;
    let mut exists = Default::default();
    // SAFETY: the locale is NUL-terminated, results go to live variables, and
    // the buffer has the length asked for, plus the final NUL.
    unsafe {
        let found = names.FindLocaleName(&HSTRING::from("en-us"), &mut index, &mut exists);
        if found.is_err() || !exists.as_bool() {
            index = 0;
        }
        let mut text = vec![0u16; names.GetStringLength(index).ok()? as usize + 1];
        names.GetString(index, &mut text).ok()?;
        text.pop();
        Some(String::from_utf16_lossy(&text))
    }
}

fn listed(family: &IDWriteFontFamily) -> Option<ListedFamily> {
    let mut out = ListedFamily { name: name(family)?, ..ListedFamily::default() };
    // SAFETY: plain calls on live objects, with indices below the count.
    unsafe {
        for i in 0..family.GetFontCount() {
            let Ok(font) = family.GetFont(i) else { continue };
            if font.GetSimulations() != DWRITE_FONT_SIMULATIONS_NONE {
                continue;
            }
            if let Some(style) = font.GetFaceNames().ok().and_then(|n| localized(&n))
                && !out.styles.contains(&style)
            {
                out.styles.push(style);
            }
            // The nearest of the nine CSS weights (Windows has 350 and 950 too).
            let weight = font.GetWeight().0.clamp(100, 900);
            let weight = u16::try_from((weight + 50) / 100 * 100).unwrap_or(400);
            if !out.weights.contains(&weight) {
                out.weights.push(weight);
            }
            out.monospace |= font.cast::<IDWriteFont1>().is_ok_and(|f| f.IsMonospacedFont().as_bool());
        }
    }
    out.weights.sort_unstable();
    out.styles.sort();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_every_windows_has() {
        let s = Session::open().expect("DirectWrite");
        let m = s.find("Arial", 700, false, None, true).expect("Arial");
        assert!(m.path.is_file() && m.family == "Arial" && !m.embolden, "{m:?}");
        // Generic families, lists, and names nobody has.
        for family in ["sans-serif", "Nobody Has This, monospace", "Nobody Has This", "Arial:style=Bold"] {
            let m = s.find(family, 400, false, None, true).expect("a font");
            assert!(m.path.is_file(), "{family}: {m:?}");
        }
        assert_eq!(s.find("Nobody Has This, Arial", 400, false, None, true).expect("a font").family, "Arial");
    }

    #[test]
    fn a_missing_character_comes_from_another_font() {
        let s = Session::open().expect("DirectWrite");
        let m = s.find("Arial", 400, false, Some('\u{2602}'), true).expect("an umbrella");
        assert_ne!(m.family, "Arial");
        assert!(m.path.is_file());
    }

    #[test]
    fn lists_families_once_and_in_order() {
        let list = Session::open().expect("DirectWrite").list();
        assert!(list.windows(2).all(|w| w[0].name < w[1].name), "sorted, no doubles");
        let consolas = list.iter().find(|f| f.name == "Consolas").expect("Consolas");
        assert!(consolas.monospace && consolas.weights.contains(&400) && consolas.weights.contains(&700));
        assert!(!list.iter().find(|f| f.name == "Arial").expect("Arial").monospace);
    }
}
