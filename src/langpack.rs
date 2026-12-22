//! Where each display language sits inside Microsoft's Windows 10 language pack ISO,
//! so that one 25 to 35 MB file can be fetched instead of the whole 6 GB.
//! The ISO is fixed (July 2020) and serves versions 2004 to 22H2.
//! Source: learn.microsoft.com/azure/virtual-desktop/language-packs

pub const ISO: &str = "https://software-static.download.prss.microsoft.com/pr/download/19041.1.191206-1406.vb_release_CLIENTLANGPACKDVD_OEM_MULTI.iso";

/// (tag, first 2048-byte sector, length in bytes) of x64\langpacks\Microsoft-Windows-Client-Language-Pack_x64_*.cab
const PACKS: &[(&str, u64, u64)] = &[
    ("ar-sa", 1002238, 33661871),
    ("bg-bg", 1018675, 24649813),
    ("cs-cz", 1030712, 33997327),
    ("da-dk", 1047313, 33453229),
    ("de-de", 1063648, 34313213),
    ("el-gr", 1080403, 35960397),
    ("en-gb", 1097962, 23850250),
    ("en-us", 1109608, 23752331),
    ("es-es", 1121206, 33760591),
    ("es-mx", 1137691, 33710969),
    ("et-ee", 1154152, 24221814),
    ("fi-fi", 1165980, 33665499),
    ("fr-ca", 1182419, 34133065),
    ("fr-fr", 1199086, 34180627),
    ("he-il", 1215776, 33518121),
    ("hr-hr", 1232143, 24272076),
    ("hu-hu", 1243995, 34386697),
    ("it-it", 1260786, 33586051),
    ("ja-jp", 1277186, 35117795),
    ("ko-kr", 1294334, 35530311),
    ("lt-lt", 1311683, 24352642),
    ("lv-lv", 1323574, 24286034),
    ("nb-no", 1335433, 33213405),
    ("nl-nl", 1351651, 33777563),
    ("pl-pl", 1368144, 34394087),
    ("pt-br", 1384938, 33953151),
    ("pt-pt", 1401517, 33502713),
    ("ro-ro", 1417876, 24311430),
    ("ru-ru", 1429747, 36995232),
    ("sk-sk", 1447812, 24393130),
    ("sl-si", 1459723, 24276732),
    ("sr-latn-rs", 1471577, 24307797),
    ("sv-se", 1483447, 33473657),
    ("th-th", 1499792, 24403307),
    ("tr-tr", 1511708, 33517383),
    ("uk-ua", 1528074, 24647321),
    ("zh-cn", 1540109, 34229151),
    ("zh-tw", 1556823, 34243253),
];

/// First and last byte of the pack inside the ISO.
pub fn range(tag: &str) -> Option<(u64, u64)> {
    PACKS.iter().find(|p| p.0.eq_ignore_ascii_case(tag)).map(|p| (p.1 * 2048, p.1 * 2048 + p.2 - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_install_language_has_a_pack() {
        for l in crate::media::LANGS {
            assert!(range(l.0).is_some(), "{}", l.0);
        }
        assert_eq!(PACKS.len(), crate::media::LANGS.len());
        // Packs lie one after another without overlap.
        for w in PACKS.windows(2) {
            assert!(w[0].1 * 2048 + w[0].2 <= w[1].1 * 2048, "{}", w[1].0);
        }
        assert_eq!(range("en-US"), Some((2_272_477_184, 2_296_229_514)));
    }
}
