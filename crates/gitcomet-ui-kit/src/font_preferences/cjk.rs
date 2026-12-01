use gitcomet_fonts::noto_cjk;

/// Git author records carry no language tag. Use the reader's preferred CJK
/// language for shared Han characters unless they chose a fallback themselves.
pub(super) fn preferred_family() -> &'static str {
    sys_locale::get_locales()
        .find_map(|locale| family_for_locale(&locale))
        .unwrap_or(noto_cjk::SIMPLIFIED_CHINESE)
}

fn family_for_locale(locale: &str) -> Option<&'static str> {
    let locale = locale.to_ascii_lowercase();
    let mut parts = locale.split('-');
    let family = match parts.next()? {
        "ja" => noto_cjk::JAPANESE,
        "ko" => noto_cjk::KOREAN,
        language @ ("zh" | "yue") => match parts.next() {
            Some("hans") => noto_cjk::SIMPLIFIED_CHINESE,
            Some("hant") => match parts.next() {
                Some("hk" | "mo") => noto_cjk::HONG_KONG,
                Some("tw") => noto_cjk::TRADITIONAL_CHINESE,
                _ if language == "yue" => noto_cjk::HONG_KONG,
                _ => noto_cjk::TRADITIONAL_CHINESE,
            },
            Some("hk" | "mo") => noto_cjk::HONG_KONG,
            Some("tw") => noto_cjk::TRADITIONAL_CHINESE,
            _ if language == "yue" => noto_cjk::HONG_KONG,
            _ => noto_cjk::SIMPLIFIED_CHINESE,
        },
        _ => return None,
    };
    Some(family)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_han_characters_follow_reader_language_script_and_region() {
        for (locale, family) in [
            ("ja-JP", noto_cjk::JAPANESE),
            ("ko", noto_cjk::KOREAN),
            ("zh", noto_cjk::SIMPLIFIED_CHINESE),
            ("zh-TW", noto_cjk::TRADITIONAL_CHINESE),
            ("zh-Hant-CN", noto_cjk::TRADITIONAL_CHINESE),
            ("zh-Hans-HK", noto_cjk::SIMPLIFIED_CHINESE),
            ("zh-Hant-HK", noto_cjk::HONG_KONG),
            ("zh-MO", noto_cjk::HONG_KONG),
            ("yue", noto_cjk::HONG_KONG),
        ] {
            assert_eq!(family_for_locale(locale), Some(family), "{locale}");
        }
        assert_eq!(family_for_locale("en-US"), None);
    }
}
