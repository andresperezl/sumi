//! Inkscape's `libfontconfig-1.dll`, loaded by path from the folder Inkscape is installed in.

use super::Args;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}
/// Dependencies (freetype, expat) are looked for beside the library.
const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 8;

type Pattern = c_void;

#[repr(C)]
struct FontSet {
    count: c_int,
    _size: c_int,
    fonts: *mut *mut Pattern,
}

/// The functions used, with the names and the signatures fontconfig documents.
struct Fc {
    init: unsafe extern "C" fn() -> *mut c_void,
    pattern_create: unsafe extern "C" fn() -> *mut Pattern,
    object_set_build: unsafe extern "C" fn(*const c_char, ...) -> *mut c_void,
    font_list: unsafe extern "C" fn(*mut c_void, *mut Pattern, *mut c_void) -> *mut FontSet,
    format: unsafe extern "C" fn(*mut Pattern, *const c_char) -> *mut c_char,
    str_free: unsafe extern "C" fn(*mut c_char),
    name_parse: unsafe extern "C" fn(*const c_char) -> *mut Pattern,
    substitute: unsafe extern "C" fn(*mut c_void, *mut Pattern, c_int) -> c_int,
    default_substitute: unsafe extern "C" fn(*mut Pattern),
    font_match: unsafe extern "C" fn(*mut c_void, *mut Pattern, *mut c_int) -> *mut Pattern,
    font_sort: unsafe extern "C" fn(
        *mut c_void,
        *mut Pattern,
        c_int,
        *mut *mut c_void,
        *mut c_int,
    ) -> *mut FontSet,
}

/// Where Inkscape is: beside the program SUMI_INKSCAPE_BINARY names, else in Program Files.
fn inkscape_bin() -> Result<PathBuf, String> {
    let from_setting = std::env::var_os("SUMI_INKSCAPE_BINARY")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let program_files = std::env::var_os("ProgramFiles")
        .map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from)
        .join("Inkscape")
        .join("bin");
    [from_setting, Some(program_files)]
        .into_iter()
        .flatten()
        .find(|d| d.join("libfontconfig-1.dll").is_file())
        .ok_or_else(|| {
            "libfontconfig-1.dll not found beside Inkscape: set SUMI_INKSCAPE_BINARY".to_string()
        })
}

/// A symbol's address as the function pointer type the field it goes into has.
///
/// # Safety
/// `T` must be a function pointer type with the signature of the function `p` is the address of.
unsafe fn function<T>(p: *mut std::ffi::c_void) -> T {
    assert_eq!(size_of::<T>(), size_of_val(&p));
    // SAFETY: both are pointer sized, and the caller vouches for the signature.
    unsafe { std::mem::transmute_copy(&p) }
}

fn load() -> Result<Fc, String> {
    let dll = inkscape_bin()?.join("libfontconfig-1.dll");
    let wide: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: a NUL-terminated path.
    let lib = unsafe {
        LoadLibraryExW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        )
    };
    if lib.is_null() {
        return Err(format!(
            "cannot load {}: {}",
            dll.display(),
            std::io::Error::last_os_error()
        ));
    }
    macro_rules! sym {
        ($name:literal) => {{
            // SAFETY: a NUL-terminated name; the type is fontconfig's documented one.
            let p = unsafe { GetProcAddress(lib, concat!($name, "\0").as_ptr()) };
            if p.is_null() {
                return Err(concat!("fontconfig has no ", $name).to_string());
            }
            // SAFETY: the field's type is the signature of that function.
            unsafe { function(p) }
        }};
    }
    Ok(Fc {
        init: sym!("FcInitLoadConfigAndFonts"),
        pattern_create: sym!("FcPatternCreate"),
        object_set_build: sym!("FcObjectSetBuild"),
        font_list: sym!("FcFontList"),
        format: sym!("FcPatternFormat"),
        str_free: sym!("FcStrFree"),
        name_parse: sym!("FcNameParse"),
        substitute: sym!("FcConfigSubstitute"),
        default_substitute: sym!("FcDefaultSubstitute"),
        font_match: sym!("FcFontMatch"),
        font_sort: sym!("FcFontSort"),
    })
}

fn c_string(s: &str) -> Result<CString, String> {
    CString::new(s).map_err(|_| "a NUL in an argument".to_string())
}

/// `format` of one pattern, as the real tools print it. The format may contain `\n` and `\t`
/// written as escapes, which the tools expand.
fn render(fc: &Fc, p: *mut Pattern, format: &CStr) -> String {
    // SAFETY: a live pattern and a NUL-terminated format; the result is freed once.
    unsafe {
        let r = (fc.format)(p, format.as_ptr());
        if r.is_null() {
            return String::new();
        }
        let s = CStr::from_ptr(r).to_string_lossy().into_owned();
        (fc.str_free)(r);
        s
    }
}

fn unescape(f: &str) -> String {
    let mut out = String::new();
    let mut it = f.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(o) => {
                out.push('\\');
                out.push(o);
            }
            None => out.push('\\'),
        }
    }
    out
}

pub fn list(a: &Args) -> Result<String, String> {
    let fc = load()?;
    let format = c_string(&unescape(&a.format))?;
    // SAFETY: calls into fontconfig with what it documents; the variadic list ends with NULL.
    unsafe {
        let config = (fc.init)();
        let pattern = match &a.pattern {
            Some(p) => (fc.name_parse)(c_string(p)?.as_ptr()),
            None => (fc.pattern_create)(),
        };
        let objects = (fc.object_set_build)(
            c"family".as_ptr(),
            c"familylang".as_ptr(),
            c"style".as_ptr(),
            c"fullname".as_ptr(),
            c"weight".as_ptr(),
            c"slant".as_ptr(),
            c"width".as_ptr(),
            c"spacing".as_ptr(),
            c"file".as_ptr(),
            c"charset".as_ptr(),
            c"color".as_ptr(),
            c"outline".as_ptr(),
            c"lang".as_ptr(),
            std::ptr::null::<c_char>(),
        );
        let set = (fc.font_list)(config, pattern, objects);
        if set.is_null() {
            return Err("fontconfig listed nothing".into());
        }
        let set = &*set;
        let mut out = String::new();
        for i in 0..set.count.max(0) as usize {
            out.push_str(&render(&fc, *set.fonts.add(i), &format));
        }
        Ok(out)
    }
}

pub fn matches(a: &Args) -> Result<String, String> {
    let fc = load()?;
    let format = c_string(&unescape(&a.format))?;
    let pattern_text = c_string(a.pattern.as_deref().unwrap_or(""))?;
    // SAFETY: calls into fontconfig with what it documents.
    unsafe {
        let config = (fc.init)();
        let pattern = (fc.name_parse)(pattern_text.as_ptr());
        (fc.substitute)(config, pattern, 0);
        (fc.default_substitute)(pattern);
        let mut result: c_int = 0;
        let mut out = String::new();
        if a.sorted {
            let set = (fc.font_sort)(config, pattern, 1, std::ptr::null_mut(), &mut result);
            if set.is_null() {
                return Err("no fonts".into());
            }
            let set = &*set;
            for i in 0..set.count.max(0) as usize {
                out.push_str(&render(&fc, *set.fonts.add(i), &format));
            }
        } else {
            let best = (fc.font_match)(config, pattern, &mut result);
            if best.is_null() {
                return Err("no match".into());
            }
            out.push_str(&render(&fc, best, &format));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn escapes_in_formats() {
        assert_eq!(
            super::unescape("%{family}\\t%{weight}\\n"),
            "%{family}\t%{weight}\n"
        );
        assert_eq!(super::unescape("a\\\\b\\x"), "a\\b\\x");
    }
}
