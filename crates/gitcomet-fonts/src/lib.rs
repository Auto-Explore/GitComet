//! Font data shared by native layout, SVG rasterization and the UI.
pub const FIRA_CODE_FONT_FAMILY: &str = "Fira Code";
pub const IBM_PLEX_SANS_FONT_FAMILY: &str = "IBM Plex Sans";
pub const LILEX_FONT_FAMILY: &str = "Lilex";

pub const FIRA_CODE_REGULAR_BYTES: &[u8] =
    include_bytes!("../assets/fira_code/FiraCode-Regular.ttf");
const FIRA_CODE_SEMIBOLD_BYTES: &[u8] = include_bytes!("../assets/fira_code/FiraCode-SemiBold.ttf");
const FIRA_CODE_BOLD_BYTES: &[u8] = include_bytes!("../assets/fira_code/FiraCode-Bold.ttf");

/// The UI face alone, for tests that shape text without the full family.
pub const IBM_PLEX_SANS_REGULAR_BYTES: &[u8] =
    include_bytes!("../assets/ibm_plex_sans/IBMPlexSans-Regular.ttf");
const IBM_PLEX_SANS_ITALIC_BYTES: &[u8] =
    include_bytes!("../assets/ibm_plex_sans/IBMPlexSans-Italic.ttf");
const IBM_PLEX_SANS_SEMIBOLD_BYTES: &[u8] =
    include_bytes!("../assets/ibm_plex_sans/IBMPlexSans-SemiBold.ttf");
const IBM_PLEX_SANS_SEMIBOLD_ITALIC_BYTES: &[u8] =
    include_bytes!("../assets/ibm_plex_sans/IBMPlexSans-SemiBoldItalic.ttf");
const IBM_PLEX_SANS_BOLD_BYTES: &[u8] =
    include_bytes!("../assets/ibm_plex_sans/IBMPlexSans-Bold.ttf");
const IBM_PLEX_SANS_BOLD_ITALIC_BYTES: &[u8] =
    include_bytes!("../assets/ibm_plex_sans/IBMPlexSans-BoldItalic.ttf");

/// The editor face alone, for tests that shape text without the full family.
pub const LILEX_REGULAR_BYTES: &[u8] = include_bytes!("../assets/lilex/Lilex-Regular.ttf");
const LILEX_ITALIC_BYTES: &[u8] = include_bytes!("../assets/lilex/Lilex-Italic.ttf");
const LILEX_SEMIBOLD_BYTES: &[u8] = include_bytes!("../assets/lilex/Lilex-SemiBold.ttf");
const LILEX_SEMIBOLD_ITALIC_BYTES: &[u8] =
    include_bytes!("../assets/lilex/Lilex-SemiBoldItalic.ttf");
const LILEX_BOLD_BYTES: &[u8] = include_bytes!("../assets/lilex/Lilex-Bold.ttf");
const LILEX_BOLD_ITALIC_BYTES: &[u8] = include_bytes!("../assets/lilex/Lilex-BoldItalic.ttf");

pub const NOTO_EMOJI_FONT_FAMILY: &str = "Noto Emoji";
pub const NOTO_EMOJI_BYTES: &[u8] = include_bytes!("../assets/noto_emoji/NotoEmoji.ttf");

pub const IBM_PLEX_SANS_ARABIC: &str = "IBM Plex Sans Arabic";
pub const IBM_PLEX_MATH: &str = "IBM Plex Math";

pub mod noto_cjk {
    pub const SIMPLIFIED_CHINESE: &str = "Noto Sans CJK SC";
    pub const TRADITIONAL_CHINESE: &str = "Noto Sans CJK TC";
    pub const HONG_KONG: &str = "Noto Sans CJK HK";
    pub const JAPANESE: &str = "Noto Sans CJK JP";
    pub const KOREAN: &str = "Noto Sans CJK KR";
}

/// Register each file once, including collections that expose several families.
pub struct FontAsset {
    pub families: &'static [&'static str],
    pub bytes: &'static [u8],
}

pub const UI_FALLBACK_FONTS: &[FontAsset] = &[
    FontAsset {
        families: &[IBM_PLEX_SANS_ARABIC],
        bytes: include_bytes!("../assets/ibm_plex_fallbacks/IBMPlexSansArabic-Regular.otf"),
    },
    FontAsset {
        families: &[IBM_PLEX_MATH],
        bytes: include_bytes!("../assets/ibm_plex_fallbacks/IBMPlexMath-Regular.otf"),
    },
    FontAsset {
        families: &[
            noto_cjk::JAPANESE,
            noto_cjk::KOREAN,
            noto_cjk::SIMPLIFIED_CHINESE,
            noto_cjk::TRADITIONAL_CHINESE,
            noto_cjk::HONG_KONG,
            "Noto Sans Mono CJK JP",
            "Noto Sans Mono CJK KR",
            "Noto Sans Mono CJK SC",
            "Noto Sans Mono CJK TC",
            "Noto Sans Mono CJK HK",
        ],
        bytes: include_bytes!("../assets/noto_sans_cjk/NotoSansCJK-Regular.ttc"),
    },
];

pub fn ui_fallback_families() -> impl Iterator<Item = &'static str> {
    UI_FALLBACK_FONTS
        .iter()
        .flat_map(|font| font.families.iter().copied())
}

pub const BUNDLED_FONT_BYTES: &[&[u8]] = &[
    NOTO_EMOJI_BYTES,
    FIRA_CODE_REGULAR_BYTES,
    FIRA_CODE_SEMIBOLD_BYTES,
    FIRA_CODE_BOLD_BYTES,
    IBM_PLEX_SANS_REGULAR_BYTES,
    IBM_PLEX_SANS_ITALIC_BYTES,
    IBM_PLEX_SANS_SEMIBOLD_BYTES,
    IBM_PLEX_SANS_SEMIBOLD_ITALIC_BYTES,
    IBM_PLEX_SANS_BOLD_BYTES,
    IBM_PLEX_SANS_BOLD_ITALIC_BYTES,
    LILEX_REGULAR_BYTES,
    LILEX_ITALIC_BYTES,
    LILEX_SEMIBOLD_BYTES,
    LILEX_SEMIBOLD_ITALIC_BYTES,
    LILEX_BOLD_BYTES,
    LILEX_BOLD_ITALIC_BYTES,
];
