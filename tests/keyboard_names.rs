//! Keys are named as printed on the keyboard in use; the mouse still gets the same code.
//! One test: the layout is process-wide state.

use lhub::art;
use lhub::keys::{self, Captured, Mods};
use lhub::labels;
use lhub::mouse::{MacroEvent, Mapping};

fn ctrl(evdev: u32) -> Mapping {
    match keys::capture(evdev + 8, Mods { ctrl: true, ..Default::default() }) {
        Captured::Action(m) => m,
        other => panic!("{other:?}"),
    }
}

#[test]
fn keys_are_named_as_on_the_keyboard() {
    let plain = [
        (111, "Delete"),
        (102, "Home"),
        (107, "End"),
        (104, "PageUp"),
        (109, "PageDown"),
        (110, "Insert"),
        (99, "PrintScreen"),
        (21, "Y"),
        (26, "["),
        (39, ";"),
    ];
    for (code, name) in plain {
        assert_eq!(labels::key_name(code), name, "without a layout, code {code}");
    }

    // The Croatian layout: Z and Y swapped, letters with marks on the punctuation keys.
    labels::set_layout(|code| match code {
        21 => Some('z'),
        44 => Some('y'),
        26 => Some('š'),
        27 => Some('đ'),
        39 => Some('č'),
        40 => Some('ć'),
        43 => Some('ž'),
        57 => Some(' '),
        _ => None,
    });
    for (code, name) in [(21, "Z"), (44, "Y"), (26, "Š"), (27, "Đ"), (39, "Č"), (40, "Ć"), (43, "Ž"), (57, "Razmak"), (30, "A")] {
        assert_eq!(labels::key_name(code), name, "code {code}");
    }
    let z = ctrl(21);
    assert_eq!(art::action_short(&z), "Ctrl+Z");
    assert_eq!(z, Mapping::Macro(vec![MacroEvent::Press(29), MacroEvent::Press(21), MacroEvent::Release(21), MacroEvent::Release(29)]));
}
