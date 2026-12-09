//! `strip_ansi` が CSI（`ESC [`）を、ECMA-48 の終端バイト（0x40-0x7E）で終えることを確かめる。
//! 終端は英字だけではない（Delete キーの `ESC [ 3 ~`、`ESC [ 1 @` など）。英字でしか終えないと、後ろの文字まで消える。

use proptest::prelude::*;
use zellij_plugin_kit::presentation::text::strip_ansi;

#[test]
fn every_final_byte_ends_a_csi_and_the_text_after_it_is_kept() {
    for last in '\x40'..='\x7e' {
        assert_eq!(strip_ansi(&format!("a\x1b[2{last}b")), "ab", "a CSI ending in {last:?}");
    }
    assert_eq!(strip_ansi("a\x1b[3~b"), "ab", "the Delete key");
    assert_eq!(strip_ansi("a\x1b[1@b"), "ab");
}

proptest! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn only_the_csi_is_removed_whatever_its_parameters_and_final_byte(
        before in "[^\x1b]{0,8}",
        // 引数（0x30-0x3F）と中間（0x20-0x2F）のバイト
        middle in "[ -?]{0,4}",
        last in (0x40u8..=0x7e).prop_map(char::from),
        after in "[^\x1b]{0,8}",
    ) {
        prop_assert_eq!(strip_ansi(&format!("{before}\x1b[{middle}{last}{after}")), format!("{before}{after}"));
    }
}
