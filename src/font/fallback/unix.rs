// SPDX-License-Identifier: MIT OR Apache-2.0

use unicode_script::Script;

use super::Fallback;

/// A platform-specific font fallback list, for Unix.
#[derive(Debug)]
pub struct PlatformFallback;

impl Fallback for PlatformFallback {
    fn common_fallback(&self) -> &'static [&'static str] {
        common_fallback()
    }

    fn forbidden_fallback(&self) -> &'static [&'static str] {
        forbidden_fallback()
    }

    fn script_fallback(
        &self,
        script: unicode_script::Script,
        locale: &str,
    ) -> &'static [&'static str] {
        script_fallback(script, locale)
    }
}

// Fallbacks to use after any script specific fallbacks
const fn common_fallback() -> &'static [&'static str] {
    //TODO: abstract style (sans/serif/monospaced)
    &[
        /* Sans-serif fallbacks */
        "Noto Sans",
        /* More sans-serif fallbacks */
        "DejaVu Sans",
        "FreeSans",
        /* Mono fallbacks */
        "Noto Sans Mono",
        "DejaVu Sans Mono",
        "FreeMono",
        /* Symbols fallbacks */
        "Noto Sans Symbols",
        "Noto Sans Symbols 2",
        "Noto Sans Symbols2",
        /* Emoji fallbacks*/
        "Noto Color Emoji",
    ]
}

// Fallbacks to never use
const fn forbidden_fallback() -> &'static [&'static str] {
    &[]
}

fn han_unification_for_locale(locale: &str) -> &'static [&'static str] {
    // The locale comes from `sys_locale`, which reports BCP-47 tags that
    // usually carry a region ("ja-JP", "ko-KR", "zh-TW"); other callers may
    // hand in POSIX-style tags ("ja_JP", "ja_JP.UTF-8"). Matching the whole
    // tag against bare language codes meant e.g. "ja-JP" fell through to the
    // Simplified Chinese default, so Japanese systems rendered Han with SC
    // glyph forms. Compare subtags instead, keeping the zh distinctions.
    let mut subtags = locale.split(['-', '_', '.', '@']);
    let lang = subtags.next().unwrap_or(locale);
    let subtag = subtags.next();
    match (lang, subtag) {
        // Japan
        ("ja", _) => &["Noto Sans CJK JP"],
        // Korea
        ("ko", _) => &["Noto Sans CJK KR"],
        // Hong Kong
        ("zh", Some("HK")) => &["Noto Sans CJK HK"],
        // Taiwan, and Traditional-script tags like "zh-Hant(-…)"
        ("zh", Some("TW")) | ("zh", Some("Hant")) => &["Noto Sans CJK TC"],
        // Simplified Chinese is the default (also catches "zh-CN" for China)
        _ => &["Noto Sans CJK SC"],
    }
}

#[cfg(feature = "fontconfig")]
mod fc {
    use alloc::boxed::Box;
    use alloc::string::String;
    use alloc::vec::Vec;
    use core::ffi::{c_char, c_int, c_void, CStr};
    use core::ptr;
    use std::collections::HashMap;
    use std::ffi::CString;
    use std::sync::{Mutex, OnceLock};

    const RTLD_LAZY: c_int = 1;
    const FC_MATCH_PATTERN: c_int = 0;
    const FC_RESULT_MATCH: c_int = 0;

    enum FcConfig {}
    enum FcPattern {}
    enum FcCharSet {}

    unsafe extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    struct LibFontconfig {
        fc_init: unsafe extern "C" fn() -> c_int,
        fc_pattern_create: unsafe extern "C" fn() -> *mut FcPattern,
        fc_pattern_destroy: unsafe extern "C" fn(*mut FcPattern),
        fc_pattern_add_string:
            unsafe extern "C" fn(*mut FcPattern, *const c_char, *const u8) -> c_int,
        fc_pattern_add_charset:
            unsafe extern "C" fn(*mut FcPattern, *const c_char, *const FcCharSet) -> c_int,
        fc_pattern_get_string:
            unsafe extern "C" fn(*const FcPattern, *const c_char, c_int, *mut *const u8) -> c_int,
        fc_charset_create: unsafe extern "C" fn() -> *mut FcCharSet,
        fc_charset_destroy: unsafe extern "C" fn(*mut FcCharSet),
        fc_charset_add_char: unsafe extern "C" fn(*mut FcCharSet, u32) -> c_int,
        fc_config_substitute: unsafe extern "C" fn(*mut FcConfig, *mut FcPattern, c_int) -> c_int,
        fc_default_substitute: unsafe extern "C" fn(*mut FcPattern),
        fc_font_match:
            unsafe extern "C" fn(*mut FcConfig, *mut FcPattern, *mut c_int) -> *mut FcPattern,
    }

    // Function pointers loaded from a permanently-opened shared library are thread-safe to read.
    unsafe impl Send for LibFontconfig {}
    unsafe impl Sync for LibFontconfig {}

    impl LibFontconfig {
        fn get() -> Option<&'static Self> {
            static LIB: OnceLock<Option<LibFontconfig>> = OnceLock::new();
            LIB.get_or_init(Self::load).as_ref()
        }

        fn load() -> Option<Self> {
            // SAFETY: Standard POSIX dlopen/dlsym of libfontconfig.so.1; handle is intentionally
            // kept open for the lifetime of the process so function pointers stay valid.
            unsafe {
                let mut handle = dlopen(c"libfontconfig.so.1".as_ptr(), RTLD_LAZY);
                if handle.is_null() {
                    handle = dlopen(c"libfontconfig.so".as_ptr(), RTLD_LAZY);
                }
                if handle.is_null() {
                    return None;
                }

                macro_rules! sym {
                    ($name:literal) => {{
                        let ptr = dlsym(handle, $name.as_ptr());
                        if ptr.is_null() {
                            return None;
                        }
                        core::mem::transmute(ptr)
                    }};
                }

                let lib = Self {
                    fc_init: sym!(c"FcInit"),
                    fc_pattern_create: sym!(c"FcPatternCreate"),
                    fc_pattern_destroy: sym!(c"FcPatternDestroy"),
                    fc_pattern_add_string: sym!(c"FcPatternAddString"),
                    fc_pattern_add_charset: sym!(c"FcPatternAddCharSet"),
                    fc_pattern_get_string: sym!(c"FcPatternGetString"),
                    fc_charset_create: sym!(c"FcCharSetCreate"),
                    fc_charset_destroy: sym!(c"FcCharSetDestroy"),
                    fc_charset_add_char: sym!(c"FcCharSetAddChar"),
                    fc_config_substitute: sym!(c"FcConfigSubstitute"),
                    fc_default_substitute: sym!(c"FcDefaultSubstitute"),
                    fc_font_match: sym!(c"FcFontMatch"),
                };
                if (lib.fc_init)() == 0 {
                    return None;
                }
                Some(lib)
            }
        }

        fn match_sans_family(&self, ch: char, locale: &str) -> Option<String> {
            // Normalize POSIX locales (e.g. "ja_JP.UTF-8" -> "ja-JP") and skip C/POSIX so
            // fontconfig uses its configured default rules.
            let norm_lang = normalize_fc_lang(locale);
            let lang_c = norm_lang.as_deref().and_then(|s| CString::new(s).ok());

            // SAFETY: All pointers are checked for null and destroyed before returning.
            unsafe {
                let pat = (self.fc_pattern_create)();
                if pat.is_null() {
                    return None;
                }
                (self.fc_pattern_add_string)(pat, c"family".as_ptr(), b"sans-serif\0".as_ptr());
                if let Some(lang) = &lang_c {
                    (self.fc_pattern_add_string)(
                        pat,
                        c"lang".as_ptr(),
                        lang.as_bytes_with_nul().as_ptr(),
                    );
                }

                let cs = (self.fc_charset_create)();
                if !cs.is_null() {
                    (self.fc_charset_add_char)(cs, u32::from(ch));
                    (self.fc_pattern_add_charset)(pat, c"charset".as_ptr(), cs);
                    (self.fc_charset_destroy)(cs);
                }

                (self.fc_config_substitute)(ptr::null_mut(), pat, FC_MATCH_PATTERN);
                (self.fc_default_substitute)(pat);

                let mut result: c_int = 0;
                let matched = (self.fc_font_match)(ptr::null_mut(), pat, &mut result);
                (self.fc_pattern_destroy)(pat);

                if matched.is_null() {
                    return None;
                }

                let family = if result == FC_RESULT_MATCH {
                    let mut fam_ptr: *const u8 = ptr::null();
                    if (self.fc_pattern_get_string)(matched, c"family".as_ptr(), 0, &mut fam_ptr)
                        == FC_RESULT_MATCH
                        && !fam_ptr.is_null()
                    {
                        CStr::from_ptr(fam_ptr.cast::<c_char>())
                            .to_str()
                            .ok()
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                    } else {
                        None
                    }
                } else {
                    None
                };

                (self.fc_pattern_destroy)(matched);
                family
            }
        }
    }

    pub(super) fn normalize_fc_lang(locale: &str) -> Option<String> {
        let base = locale.split(['.', '@']).next().unwrap_or("").trim();
        if base.is_empty()
            || base.eq_ignore_ascii_case("c")
            || base.eq_ignore_ascii_case("posix")
        {
            return None;
        }
        Some(base.replace('_', "-"))
    }

    /// Resolve a CJK sans-serif fallback list by consulting fontconfig for `(sample_char, locale)`
    /// and appending the static locale-based fallback list as a safety net.
    pub(super) fn cached_cjk_fallback(
        sample_char: char,
        locale: &str,
        static_fallback: &'static [&'static str],
    ) -> &'static [&'static str] {
        static CACHE: OnceLock<Mutex<HashMap<(u32, String), &'static [&'static str]>>> =
            OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let key = (
            u32::from(sample_char),
            normalize_fc_lang(locale).unwrap_or_default(),
        );

        if let Ok(guard) = cache.lock() {
            if let Some(&cached) = guard.get(&key) {
                return cached;
            }
        }

        let resolved = LibFontconfig::get()
            .and_then(|lib| lib.match_sans_family(sample_char, locale))
            .map_or(static_fallback, |fc_family| {
                if static_fallback.first() == Some(&fc_family.as_str()) {
                    static_fallback
                } else {
                    let leaked: &'static str = Box::leak(fc_family.into_boxed_str());
                    let mut list = Vec::with_capacity(1 + static_fallback.len());
                    list.push(leaked);
                    for &fb in static_fallback {
                        if fb != leaked {
                            list.push(fb);
                        }
                    }
                    Box::leak(list.into_boxed_slice())
                }
            });

        if let Ok(mut guard) = cache.lock() {
            guard.entry(key).or_insert(resolved)
        } else {
            resolved
        }
    }
}

fn cjk_fallback(sample_char: char, locale: &str) -> &'static [&'static str] {
    let static_fallback = han_unification_for_locale(locale);
    #[cfg(feature = "fontconfig")]
    {
        fc::cached_cjk_fallback(sample_char, locale, static_fallback)
    }
    #[cfg(not(feature = "fontconfig"))]
    {
        let _ = sample_char;
        static_fallback
    }
}

fn han_unification(locale: &str) -> &'static [&'static str] {
    cjk_fallback('漢', locale)
}

// Fallbacks to use per script
fn script_fallback(script: Script, locale: &str) -> &'static [&'static str] {
    //TODO: abstract style (sans/serif/monospaced)
    match script {
        Script::Adlam => &["Noto Sans Adlam", "Noto Sans Adlam Unjoined"],
        Script::Arabic => &["Noto Sans Arabic"],
        Script::Armenian => &["Noto Sans Armenian"],
        Script::Bengali => &["Noto Sans Bengali"],
        Script::Bopomofo => han_unification(locale),
        //TODO: DejaVu Sans would typically be selected for braille characters,
        // but this breaks alignment when used alongside monospaced text.
        // By requesting the use of FreeMono first, this issue can be avoided.
        Script::Braille => &["FreeMono"],
        Script::Buhid => &["Noto Sans Buhid"],
        Script::Chakma => &["Noto Sans Chakma"],
        Script::Cherokee => &["Noto Sans Cherokee"],
        Script::Deseret => &["Noto Sans Deseret"],
        Script::Devanagari => &["Noto Sans Devanagari"],
        Script::Ethiopic => &["Noto Sans Ethiopic"],
        Script::Georgian => &["Noto Sans Georgian"],
        Script::Gothic => &["Noto Sans Gothic"],
        Script::Grantha => &["Noto Sans Grantha"],
        Script::Gujarati => &["Noto Sans Gujarati"],
        Script::Gurmukhi => &["Noto Sans Gurmukhi"],
        Script::Han => han_unification(locale),
        Script::Hangul => cjk_fallback('한', "ko"),
        Script::Hanunoo => &["Noto Sans Hanunoo"],
        Script::Hebrew => &["Noto Sans Hebrew"],
        Script::Hiragana => cjk_fallback('あ', "ja"),
        Script::Javanese => &["Noto Sans Javanese"],
        Script::Kannada => &["Noto Sans Kannada"],
        Script::Katakana => cjk_fallback('ア', "ja"),
        Script::Khmer => &["Noto Sans Khmer"],
        Script::Lao => &["Noto Sans Lao"],
        Script::Malayalam => &["Noto Sans Malayalam"],
        Script::Mongolian => &["Noto Sans Mongolian"],
        Script::Myanmar => &["Noto Sans Myanmar"],
        Script::Oriya => &["Noto Sans Oriya"],
        Script::Runic => &["Noto Sans Runic"],
        Script::Sinhala => &["Noto Sans Sinhala"],
        Script::Syriac => &["Noto Sans Syriac"],
        Script::Tagalog => &["Noto Sans Tagalog"],
        Script::Tagbanwa => &["Noto Sans Tagbanwa"],
        Script::Tai_Le => &["Noto Sans Tai Le"],
        Script::Tai_Tham => &["Noto Sans Tai Tham"],
        Script::Tai_Viet => &["Noto Sans Tai Viet"],
        Script::Tamil => &["Noto Sans Tamil"],
        Script::Telugu => &["Noto Sans Telugu"],
        Script::Thaana => &["Noto Sans Thaana"],
        Script::Thai => &["Noto Sans Thai"],
        //TODO: no sans script?
        Script::Tibetan => &["Noto Serif Tibetan"],
        Script::Tifinagh => &["Noto Sans Tifinagh"],
        Script::Vai => &["Noto Sans Vai"],
        //TODO: Use han_unification?
        Script::Yi => &["Noto Sans Yi", "Noto Sans CJK SC"],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::han_unification_for_locale;

    #[test]
    fn han_unification_handles_locales_with_region_subtags() {
        // Bare language codes (previous behavior, still supported)
        assert_eq!(han_unification_for_locale("ja"), &["Noto Sans CJK JP"]);
        assert_eq!(han_unification_for_locale("ko"), &["Noto Sans CJK KR"]);
        // BCP-47 tags as reported by sys_locale
        assert_eq!(han_unification_for_locale("ja-JP"), &["Noto Sans CJK JP"]);
        assert_eq!(han_unification_for_locale("ko-KR"), &["Noto Sans CJK KR"]);
        assert_eq!(han_unification_for_locale("zh-HK"), &["Noto Sans CJK HK"]);
        assert_eq!(han_unification_for_locale("zh-TW"), &["Noto Sans CJK TC"]);
        assert_eq!(han_unification_for_locale("zh-Hant"), &["Noto Sans CJK TC"]);
        assert_eq!(
            han_unification_for_locale("zh-Hant-TW"),
            &["Noto Sans CJK TC"]
        );
        // POSIX-style tags
        assert_eq!(han_unification_for_locale("ja_JP"), &["Noto Sans CJK JP"]);
        assert_eq!(
            han_unification_for_locale("ja_JP.UTF-8"),
            &["Noto Sans CJK JP"]
        );
        assert_eq!(
            han_unification_for_locale("zh_HK.UTF-8"),
            &["Noto Sans CJK HK"]
        );
        // Simplified Chinese default
        assert_eq!(han_unification_for_locale("zh"), &["Noto Sans CJK SC"]);
        assert_eq!(han_unification_for_locale("zh-CN"), &["Noto Sans CJK SC"]);
        assert_eq!(han_unification_for_locale("zh-Hans"), &["Noto Sans CJK SC"]);
        assert_eq!(han_unification_for_locale("en-US"), &["Noto Sans CJK SC"]);
    }

    #[cfg(feature = "fontconfig")]
    #[test]
    fn normalizes_fontconfig_lang_tags() {
        use super::fc::normalize_fc_lang;

        assert_eq!(normalize_fc_lang("ja_JP.UTF-8").as_deref(), Some("ja-JP"));
        assert_eq!(normalize_fc_lang("en-US").as_deref(), Some("en-US"));
        assert_eq!(normalize_fc_lang("zh_TW@euro").as_deref(), Some("zh-TW"));
        assert_eq!(normalize_fc_lang("C.UTF-8"), None);
        assert_eq!(normalize_fc_lang("POSIX"), None);
        assert_eq!(normalize_fc_lang(""), None);
    }
}
