//! Punctuation of the success message and the contrast of a switched-off button.

use lhub::labels;

#[test]
fn success_sentences_are_separated_by_a_full_stop() {
    let t = labels::headset_success(false, &["ekvilizator 0 0 0 0 0 0 0 0 0 0".into()], true);
    assert_eq!(t, "Zapisano i provjereno: ekvilizator 0 0 0 0 0 0 0 0 0 0. Prva kopija spremljena.");
    assert!(!t.contains("0 Prva"));
    // Already a full sentence: no second full stop.
    let t = labels::headset_success(false, &["sve je isto.".into()], true);
    assert!(t.contains("isto. Prva"), "{t}");
    assert!(!t.contains(".."));
    let t = labels::headset_success(true, &[], true);
    assert_eq!(t, "Vraćeno. Prva kopija spremljena.");
    assert_eq!(labels::sentence("a"), "a.");
    assert_eq!(labels::sentence("a…"), "a…");
}

fn lin(c: f64) -> f64 {
    let c = c / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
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

/// The tile: style.css `.shell` rgba(16,21,29,0.91), `.card` white 0.05, switched-off button
/// white 0.05; text #B4B4AE. Worst case: a white desktop behind the translucent window.
#[test]
fn switched_off_label_has_enough_contrast() {
    let css = include_str!("../src/style.css");
    assert!(css.contains(
        ".shell button.chip:disabled,\n.shell dropdown:disabled > button { color: #B4B4AE; background: rgba(255, 255, 255, 0.05); }"
    ));
    // The theme must not fade the text on top of that.
    assert!(css.contains(".shell dropdown:disabled > button { filter: none; opacity: 1; }"));
    let text = [180.0, 180.0, 174.0];
    for desktop in [[255.0; 3], [0.0; 3]] {
        let shell = over([16.0, 21.0, 29.0], 0.91, desktop);
        let card = over([255.0; 3], 0.05, shell);
        let tile = over([255.0; 3], 0.05, card);
        let r = ratio(text, tile);
        assert!(r >= 4.5, "contrast {r:.2} on {desktop:?}");
    }
}

/// Another sentence is put after these ("… Ništa nije vraćeno."), so each ends its own.
#[test]
fn headset_read_errors_are_whole_sentences() {
    use lhub::g733::ReadError;
    for e in [ReadError::NotConnected, ReadError::Offline("x".into()), ReadError::Busy, ReadError::Other("x".into())] {
        assert!(e.text().ends_with('.'), "{}", e.text());
    }
}
