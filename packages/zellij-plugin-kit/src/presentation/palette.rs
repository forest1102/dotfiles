//! rose-pine（main）のパレット。`modules/home/zellij.nix` のテーマと同じ値。
//! 描画する plugin はここから色を取る（色の値を各所に書かない）。

pub type Rgb = (u8, u8, u8);

pub const BASE: Rgb = (25, 23, 36);
pub const SURFACE: Rgb = (31, 29, 46);
pub const HIGHLIGHT_MED: Rgb = (64, 61, 82);
pub const HIGHLIGHT_HIGH: Rgb = (82, 79, 103);
pub const MUTED: Rgb = (110, 106, 134);
pub const SUBTLE: Rgb = (144, 140, 170);
pub const TEXT: Rgb = (224, 222, 244);
pub const LOVE: Rgb = (235, 111, 146);
pub const GOLD: Rgb = (246, 193, 119);
pub const ROSE: Rgb = (235, 188, 186);
pub const PINE: Rgb = (49, 116, 143);
pub const FOAM: Rgb = (156, 207, 216);
pub const IRIS: Rgb = (196, 167, 231);

/// サイドバーなど、plugin のペイン全体を塗る色。端末の背景（base）より少し明るい。
pub const PANEL: Rgb = SURFACE;
/// 一覧のキーボードカーソルがある行の帯。
pub const SELECTED: Rgb = HIGHLIGHT_HIGH;
/// 今のタブなど、強調する行の帯。
pub const CURRENT: Rgb = HIGHLIGHT_MED;

/// 前景色を変える SGR。
pub fn fg((r, g, b): Rgb) -> String {
    format!("\x1b[38;2;{r};{g};{b}m")
}

/// 背景色を変える SGR。
pub fn bg((r, g, b): Rgb) -> String {
    format!("\x1b[48;2;{r};{g};{b}m")
}

/// 背景を `color` にする SGR。`None` は端末の既定の背景に戻す。
pub fn bg_or_default(color: Option<Rgb>) -> String {
    color.map_or_else(|| "\x1b[49m".to_string(), bg)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2 色の対比（WCAG の相対輝度の比）。Ghostty の `minimum-contrast` は、これが小さい前景色と背景色の組を塗り替える。
    fn contrast(a: Rgb, b: Rgb) -> f64 {
        fn luminance((r, g, b): Rgb) -> f64 {
            let linear = |c: u8| {
                let c = f64::from(c) / 255.0;
                if c <= 0.03928 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
        }
        let (la, lb) = (luminance(a), luminance(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// Ghostty の `minimum-contrast = 1.1` を下回る組は、端末に色を塗り替えられて見た目が崩れる。
    const MIN_CONTRAST: f64 = 1.1;
    /// 読ませる文字の下限。パネルの上でも、今のタブの帯やカーソルの帯の上でも、これを割らない。
    const READABLE: f64 = 2.0;

    fn on(floor: f64, text: &[Rgb], backgrounds: &[Rgb]) {
        for &t in text {
            for &b in backgrounds {
                assert!(contrast(t, b) >= floor, "{t:?} on {b:?} is {:.2}, below {floor}", contrast(t, b));
            }
        }
    }

    #[test]
    fn text_can_be_read_on_the_panel_and_on_both_bands() {
        // サイドバーで使う文字色（見出し・ヒント・バッジ・状態の記号・アイコン・棒）
        on(READABLE, &[TEXT, SUBTLE, FOAM, IRIS, GOLD, LOVE], &[PANEL, CURRENT, SELECTED]);
        // muted は帯の上には出さない（カーソルの帯の上では 1.52 しかない）。パネルの上のバーの区切りだけ
        on(READABLE, &[MUTED], &[PANEL]);
        // 丸いラベルの中の文字
        on(READABLE, &[BASE], &[PINE, GOLD, LOVE, ROSE, IRIS]);
        on(READABLE, &[IRIS], &[CURRENT]);
        // ペインの枠。フォーカスのない枠の色はタイトルの文字にも使われる（背景は base）
        on(READABLE, &[HIGHLIGHT_HIGH, FOAM], &[BASE]);
    }

    #[test]
    fn shapes_and_faint_text_are_not_recoloured_by_the_terminal() {
        // 丸い端は文字ではなく図形なので、読みやすさの下限（2.0）ではなく、塗り替えられない下限（1.1）で見る。session の丸いラベルの端（CURRENT）は 1.58
        on(MIN_CONTRAST, &[PINE, GOLD, LOVE, ROSE, IRIS, CURRENT], &[PANEL]);
        // 半分に薄めた（faint）枠の色。積んだペインの余白の行などに出る
        let mid = |a: u8, b: u8| ((u16::from(a) + u16::from(b)) / 2) as u8;
        let faint = |(r, g, b): Rgb, (br, bg, bb): Rgb| (mid(r, br), mid(g, bg), mid(b, bb));
        on(MIN_CONTRAST, &[faint(HIGHLIGHT_HIGH, BASE)], &[BASE]);
    }
}
