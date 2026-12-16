//! A tiny fontconfig binding, loaded with `dlopen` at run time.
//!
//! Why our own: we need about twenty functions, want no link-time dependency
//! (Horalux must start, with its bundled font, on a system without
//! fontconfig) and want a failure to load to be a value, never a panic. A
//! hand-written table of typed function pointers over `libloading` does
//! exactly that in a couple of hundred lines; the `-sys` crates either link
//! the library or panic from a lazy static when it is missing.
//!
//! Memory: a loaded fontconfig configuration maps the font caches of the
//! whole system (several MB on a desktop with many fonts). We therefore load
//! one only while resolving fonts ([`Session`]) and destroy it right after;
//! the renderer keeps what it resolved.

#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char, c_int};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};

use libloading::Library;

#[repr(C)]
struct FcPattern {
    _opaque: [u8; 0],
}
#[repr(C)]
struct FcConfig {
    _opaque: [u8; 0],
}
#[repr(C)]
struct FcObjectSet {
    _opaque: [u8; 0],
}
#[repr(C)]
struct FcCharSet {
    _opaque: [u8; 0],
}
#[repr(C)]
struct FcFontSet {
    nfont: c_int,
    sfont: c_int,
    fonts: *mut *mut FcPattern,
}

const FC_RESULT_MATCH: c_int = 0;
const FC_MATCH_PATTERN: c_int = 0;
const FC_SLANT_ROMAN: c_int = 0;
const FC_SLANT_ITALIC: c_int = 100;
const FC_MONO: c_int = 100;
const FC_DUAL: c_int = 90;
const FC_CHARCELL: c_int = 110;

/// The function table. Field names are the C names without the `Fc` prefix.
struct Api {
    _lib: Library,
    init_load_config_and_fonts: unsafe extern "C" fn() -> *mut FcConfig,
    config_destroy: unsafe extern "C" fn(*mut FcConfig),
    name_parse: unsafe extern "C" fn(*const u8) -> *mut FcPattern,
    pattern_create: unsafe extern "C" fn() -> *mut FcPattern,
    pattern_destroy: unsafe extern "C" fn(*mut FcPattern),
    pattern_del: unsafe extern "C" fn(*mut FcPattern, *const c_char) -> c_int,
    pattern_add_integer: unsafe extern "C" fn(*mut FcPattern, *const c_char, c_int) -> c_int,
    pattern_add_bool: unsafe extern "C" fn(*mut FcPattern, *const c_char, c_int) -> c_int,
    pattern_add_char_set: unsafe extern "C" fn(*mut FcPattern, *const c_char, *const FcCharSet) -> c_int,
    pattern_get_string: unsafe extern "C" fn(*const FcPattern, *const c_char, c_int, *mut *mut u8) -> c_int,
    pattern_get_integer: unsafe extern "C" fn(*const FcPattern, *const c_char, c_int, *mut c_int) -> c_int,
    pattern_get_bool: unsafe extern "C" fn(*const FcPattern, *const c_char, c_int, *mut c_int) -> c_int,
    config_substitute: unsafe extern "C" fn(*mut FcConfig, *mut FcPattern, c_int) -> c_int,
    default_substitute: unsafe extern "C" fn(*mut FcPattern),
    font_match: unsafe extern "C" fn(*mut FcConfig, *mut FcPattern, *mut c_int) -> *mut FcPattern,
    font_list: unsafe extern "C" fn(*mut FcConfig, *mut FcPattern, *mut FcObjectSet) -> *mut FcFontSet,
    font_set_destroy: unsafe extern "C" fn(*mut FcFontSet),
    object_set_create: unsafe extern "C" fn() -> *mut FcObjectSet,
    object_set_add: unsafe extern "C" fn(*mut FcObjectSet, *const c_char) -> c_int,
    object_set_destroy: unsafe extern "C" fn(*mut FcObjectSet),
    char_set_create: unsafe extern "C" fn() -> *mut FcCharSet,
    char_set_add_char: unsafe extern "C" fn(*mut FcCharSet, u32) -> c_int,
    char_set_destroy: unsafe extern "C" fn(*mut FcCharSet),
}

/// Why fontconfig could not be used.
#[derive(Debug, thiserror::Error)]
pub(crate) enum LoadError {
    /// The library is not installed.
    #[error("fontconfig not available: {0}")]
    Library(#[source] libloading::Error),
    /// The library lacks a function we need (a very old version).
    #[error("fontconfig: {name} missing: {source}")]
    Symbol {
        /// The C function.
        name: &'static str,
        /// The loader's error.
        source: libloading::Error,
    },
}

impl Api {
    fn load() -> Result<Self, LoadError> {
        // SAFETY: loading fontconfig runs its (well-behaved) library
        // constructors only; it has no initialisation-order requirements.
        let lib = unsafe { Library::new("libfontconfig.so.1") }
            .or_else(|_| unsafe { Library::new("libfontconfig.so") })
            .map_err(LoadError::Library)?;
        macro_rules! sym {
            ($name:literal) => {{
                // SAFETY: the symbol has the C signature declared in the
                // field this initialises (fontconfig.h, stable since 2.x).
                let s = unsafe { lib.get(concat!($name, "\0").as_bytes()) };
                *s.map_err(|source| LoadError::Symbol { name: $name, source })?
            }};
        }
        Ok(Self {
            init_load_config_and_fonts: sym!("FcInitLoadConfigAndFonts"),
            config_destroy: sym!("FcConfigDestroy"),
            name_parse: sym!("FcNameParse"),
            pattern_create: sym!("FcPatternCreate"),
            pattern_destroy: sym!("FcPatternDestroy"),
            pattern_del: sym!("FcPatternDel"),
            pattern_add_integer: sym!("FcPatternAddInteger"),
            pattern_add_bool: sym!("FcPatternAddBool"),
            pattern_add_char_set: sym!("FcPatternAddCharSet"),
            pattern_get_string: sym!("FcPatternGetString"),
            pattern_get_integer: sym!("FcPatternGetInteger"),
            pattern_get_bool: sym!("FcPatternGetBool"),
            config_substitute: sym!("FcConfigSubstitute"),
            default_substitute: sym!("FcDefaultSubstitute"),
            font_match: sym!("FcFontMatch"),
            font_list: sym!("FcFontList"),
            font_set_destroy: sym!("FcFontSetDestroy"),
            object_set_create: sym!("FcObjectSetCreate"),
            object_set_add: sym!("FcObjectSetAdd"),
            object_set_destroy: sym!("FcObjectSetDestroy"),
            char_set_create: sym!("FcCharSetCreate"),
            char_set_add_char: sym!("FcCharSetAddChar"),
            char_set_destroy: sym!("FcCharSetDestroy"),
            _lib: lib,
        })
    }
}

/// The library while at least one [`Session`] uses it. When the last session
/// ends the library is unloaded again (`dlclose`), returning its code and
/// data pages: a clock looks fonts up only when its settings change.
static LOADED: Mutex<Weak<Api>> = Mutex::new(Weak::new());
/// Serialises every call: older fontconfig versions are not thread-safe.
static CALLS: Mutex<()> = Mutex::new(());

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn api() -> Option<Arc<Api>> {
    let mut loaded = lock(&LOADED);
    if let Some(api) = loaded.upgrade() {
        return Some(api);
    }
    match Api::load() {
        Ok(api) => {
            let api = Arc::new(api);
            *loaded = Arc::downgrade(&api);
            Some(api)
        }
        Err(e) => {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| tracing::info!("{e}; using the bundled font only"));
            None
        }
    }
}

/// A font file chosen by fontconfig.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Match {
    /// The file.
    pub path: PathBuf,
    /// The face in a collection (the low 16 bits of `FC_INDEX`).
    pub index: u32,
    /// The family fontconfig chose.
    pub family: String,
    /// Fontconfig asks for synthetic emboldening (no bold face exists).
    pub embolden: bool,
    /// The face is upright although italic was asked for (synthesise it).
    pub fake_italic: bool,
}

/// One family for the font pickers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct ListedFamily {
    pub name: String,
    pub styles: Vec<String>,
    pub weights: Vec<u16>,
    pub monospace: bool,
}

/// A loaded configuration; destroyed when dropped.
pub(crate) struct Session {
    api: Arc<Api>,
    config: *mut FcConfig,
}

// SAFETY: the configuration is only touched while holding the global lock
// (every method and `Drop` take it), so it may move between threads.
unsafe impl Send for Session {}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("fontconfig::Session")
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _guard = lock(&CALLS);
        // SAFETY: `config` came from FcInitLoadConfigAndFonts and is
        // destroyed exactly once, under the lock.
        unsafe { (self.api.config_destroy)(self.config) };
    }
}

/// CSS weight (100..900) to fontconfig's scale (`FcWeightFromOpenType`).
pub(crate) fn weight_to_fc(css: u16) -> c_int {
    const MAP: [(f32, f32); 9] = [
        (100.0, 0.0),
        (200.0, 40.0),
        (300.0, 50.0),
        (400.0, 80.0),
        (500.0, 100.0),
        (600.0, 180.0),
        (700.0, 200.0),
        (800.0, 205.0),
        (900.0, 210.0),
    ];
    let w = f32::from(css.clamp(100, 900));
    let i = MAP.iter().position(|&(c, _)| c >= w).unwrap_or(MAP.len() - 1).max(1);
    let ((c0, f0), (c1, f1)) = (MAP[i - 1], MAP[i]);
    (f0 + (f1 - f0) * (w - c0) / (c1 - c0)).round() as c_int
}

/// Fontconfig's weight scale back to CSS (nearest of the nine weights).
pub(crate) fn weight_from_fc(fc: c_int) -> u16 {
    (1..=9u16).map(|i| i * 100).min_by_key(|&c| (weight_to_fc(c) - fc).abs()).unwrap_or(400)
}

const FAMILY: &CStr = c"family";
const STYLE: &CStr = c"style";
const WEIGHT: &CStr = c"weight";
const SLANT: &CStr = c"slant";
const FILE: &CStr = c"file";
const INDEX: &CStr = c"index";
const SPACING: &CStr = c"spacing";
const CHARSET: &CStr = c"charset";
const EMBOLDEN: &CStr = c"embolden";
const OUTLINE: &CStr = c"outline";

impl Session {
    /// Load the configuration and font caches, or `None` without fontconfig.
    pub(crate) fn open() -> Option<Self> {
        let api = api()?;
        let config = {
            let _guard = lock(&CALLS);
            // SAFETY: no preconditions; NULL means failure.
            unsafe { (api.init_load_config_and_fonts)() }
        };
        (!config.is_null()).then_some(Self { api, config })
    }

    /// The best font for a family name or fontconfig pattern
    /// (`"Inter"`, `"sans-serif"`, `"Fira Sans:style=Book"`), a CSS weight
    /// and slant, optionally required to contain `ch`. With `outline`,
    /// only scalable outline fonts qualify (colour bitmap fonts do not).
    pub(crate) fn find(
        &self,
        family: &str,
        weight: u16,
        italic: bool,
        ch: Option<char>,
        outline: bool,
    ) -> Option<Match> {
        let a = &*self.api;
        let _guard = lock(&CALLS);
        let name = CString::new(family.replace(['\0'], "")).ok()?;
        // SAFETY: `name` is NUL-terminated; NULL means a parse error.
        let pat = unsafe { (a.name_parse)(name.as_ptr().cast()) };
        let pat = if pat.is_null() {
            // SAFETY: no preconditions.
            unsafe { (a.pattern_create)() }
        } else {
            pat
        };
        if pat.is_null() {
            return None;
        }
        let want_slant = if italic { FC_SLANT_ITALIC } else { FC_SLANT_ROMAN };
        // SAFETY: `pat` is a valid pattern owned by us until the destroy
        // below; object names are NUL-terminated static strings; the charset
        // is copied by FcPatternAddCharSet and destroyed by us.
        unsafe {
            if !family.contains(":") || !family.contains("weight") {
                (a.pattern_del)(pat, WEIGHT.as_ptr());
                (a.pattern_add_integer)(pat, WEIGHT.as_ptr(), weight_to_fc(weight));
            }
            if !family.contains(":") || !family.contains("slant") {
                (a.pattern_del)(pat, SLANT.as_ptr());
                (a.pattern_add_integer)(pat, SLANT.as_ptr(), want_slant);
            }
            if outline {
                (a.pattern_add_bool)(pat, OUTLINE.as_ptr(), 1);
            }
            if let Some(ch) = ch {
                let cs = (a.char_set_create)();
                if !cs.is_null() {
                    (a.char_set_add_char)(cs, u32::from(ch));
                    (a.pattern_add_char_set)(pat, CHARSET.as_ptr(), cs);
                    (a.char_set_destroy)(cs);
                }
            }
            (a.config_substitute)(self.config, pat, FC_MATCH_PATTERN);
            (a.default_substitute)(pat);
            let mut result = 0;
            let found = (a.font_match)(self.config, pat, &mut result);
            (a.pattern_destroy)(pat);
            if found.is_null() {
                return None;
            }
            let m = self.read_match(found, want_slant);
            (a.pattern_destroy)(found);
            m
        }
    }

    /// Read file, index and synthesis flags from a matched pattern.
    ///
    /// # Safety
    /// `p` must be a valid pattern.
    unsafe fn read_match(&self, p: *mut FcPattern, want_slant: c_int) -> Option<Match> {
        // SAFETY: forwarded from the caller.
        unsafe {
            let path = PathBuf::from(self.get_string(p, FILE, 0)?);
            let index = self.get_int(p, INDEX).unwrap_or(0);
            let family = self.get_string(p, FAMILY, 0).unwrap_or_default();
            let mut b = 0;
            let embolden =
                (self.api.pattern_get_bool)(p, EMBOLDEN.as_ptr(), 0, &mut b) == FC_RESULT_MATCH && b != 0;
            let slant = self.get_int(p, SLANT).unwrap_or(FC_SLANT_ROMAN);
            Some(Match {
                path,
                index: (index & 0xffff) as u32,
                family,
                embolden,
                fake_italic: want_slant != FC_SLANT_ROMAN && slant == FC_SLANT_ROMAN,
            })
        }
    }

    /// # Safety
    /// `p` must be a valid pattern.
    unsafe fn get_string(&self, p: *const FcPattern, object: &CStr, n: c_int) -> Option<String> {
        let mut s: *mut u8 = std::ptr::null_mut();
        // SAFETY: `p` is valid (caller); the returned string is owned by
        // the pattern and copied before the pattern can go away.
        unsafe {
            if (self.api.pattern_get_string)(p, object.as_ptr(), n, &mut s) != FC_RESULT_MATCH || s.is_null()
            {
                return None;
            }
            Some(CStr::from_ptr(s.cast()).to_string_lossy().into_owned())
        }
    }

    /// # Safety
    /// `p` must be a valid pattern.
    unsafe fn get_int(&self, p: *const FcPattern, object: &CStr) -> Option<c_int> {
        let mut i = 0;
        // SAFETY: `p` is valid (caller).
        (unsafe { (self.api.pattern_get_integer)(p, object.as_ptr(), 0, &mut i) } == FC_RESULT_MATCH)
            .then_some(i)
    }

    /// Every outline font family installed, merged by family name.
    pub(crate) fn list(&self) -> Vec<ListedFamily> {
        let a = &*self.api;
        let _guard = lock(&CALLS);
        let mut out: std::collections::BTreeMap<String, ListedFamily> = std::collections::BTreeMap::new();
        // SAFETY: every object created here is destroyed here; patterns in
        // the font set are only read while the set is alive.
        unsafe {
            let pat = (a.pattern_create)();
            let os = (a.object_set_create)();
            if pat.is_null() || os.is_null() {
                return Vec::new();
            }
            (a.pattern_add_bool)(pat, OUTLINE.as_ptr(), 1);
            for o in [FAMILY, STYLE, WEIGHT, SPACING] {
                (a.object_set_add)(os, o.as_ptr());
            }
            let set = (a.font_list)(self.config, pat, os);
            (a.object_set_destroy)(os);
            (a.pattern_destroy)(pat);
            if set.is_null() {
                return Vec::new();
            }
            let n = usize::try_from((*set).nfont).unwrap_or(0);
            for i in 0..n {
                let p = *(*set).fonts.add(i);
                if p.is_null() {
                    continue;
                }
                let Some(name) = self.get_string(p, FAMILY, 0) else { continue };
                let entry =
                    out.entry(name.clone()).or_insert_with(|| ListedFamily { name, ..Default::default() });
                if let Some(style) = self.get_string(p, STYLE, 0)
                    && !entry.styles.contains(&style)
                {
                    entry.styles.push(style);
                }
                if let Some(w) = self.get_int(p, WEIGHT) {
                    let w = weight_from_fc(w);
                    if !entry.weights.contains(&w) {
                        entry.weights.push(w);
                    }
                }
                if let Some(s) = self.get_int(p, SPACING) {
                    entry.monospace |= matches!(s, FC_MONO | FC_DUAL | FC_CHARCELL);
                }
            }
            (a.font_set_destroy)(set);
        }
        let mut v: Vec<ListedFamily> = out.into_values().collect();
        for f in &mut v {
            f.weights.sort_unstable();
            f.styles.sort();
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_round_trip() {
        assert_eq!(weight_to_fc(400), 80);
        assert_eq!(weight_to_fc(700), 200);
        assert_eq!(weight_to_fc(100), 0);
        assert_eq!(weight_to_fc(450), 90);
        for w in (100..=900).step_by(100) {
            assert_eq!(weight_from_fc(weight_to_fc(w)), w);
        }
    }

    #[test]
    fn finds_generic_families_when_available() {
        let Some(s) = Session::open() else { return };
        let m = s.find("sans-serif", 400, false, None, true).expect("a sans-serif font");
        assert!(m.path.exists(), "{m:?}");
        let digit = s.find("monospace", 700, false, Some('7'), true);
        assert!(digit.is_some());
        assert!(!s.list().is_empty());
    }
}
