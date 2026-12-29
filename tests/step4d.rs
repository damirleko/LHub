//! Step 4d: success message punctuation (point 3) and the "isključena" contrast (point 4).

use moji_uredjaji::labels;

#[test]
fn success_sentences_are_separated_by_a_full_stop() {
    let t = labels::headset_success(false, &["ekvilizator 0 0 0 0 0 0 0 0 0 0".into()], true);
    assert_eq!(t, "Zapisano i provjereno: ekvilizator 0 0 0 0 0 0 0 0 0 0. Prva kopija slušalica je spremljena.");
    assert!(!t.contains("0 Prva"));
    // Already a full sentence: no second full stop.
    let t = labels::headset_success(false, &["sve je isto.".into()], true);
    assert!(t.contains("isto. Prva"), "{t}");
    assert!(!t.contains(".."));
    let t = labels::headset_success(true, &[], true);
    assert_eq!(t, "Vraćeno. Slušalice opet imaju postavke iz prve kopije. Prva kopija slušalica je spremljena.");
    assert_eq!(labels::sentence("a"), "a.");
    assert_eq!(labels::sentence("a…"), "a…");
}

fn lin(c: f64) -> f64 {
    let c = c / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn lum(c: [f64; 3]) -> f64 {
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn over(top: [f64; 3], alpha: f64, under: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| top[i] * alpha + under[i] * (1.0 - alpha))
}

fn ratio(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// The tile: style.css `.shell` rgba(16,21,29,0.91), `.card` white 0.05, switched-off tile
/// white 0.03; text #B4B4AE. Worst case: a white desktop behind the translucent window.
#[test]
fn switched_off_label_has_enough_contrast() {
    let css = include_str!("../src/style.css");
    assert!(css.contains("button.chip.off .tilesmall { opacity: 1; color: #B4B4AE; }"));
    assert!(css.contains(".chip.off { color: #B4B4AE; }"));
    let text = [180.0, 180.0, 174.0];
    for desktop in [[255.0; 3], [0.0; 3]] {
        let shell = over([16.0, 21.0, 29.0], 0.91, desktop);
        let card = over([255.0; 3], 0.05, shell);
        let tile = over([255.0; 3], 0.03, card);
        let r = ratio(text, tile);
        assert!(r >= 4.5, "contrast {r:.2} on {desktop:?}");
    }
}
