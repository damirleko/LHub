//! Read-only check on the real G502 HERO (run by hand with `--ignored`). Only the read
//! functions of 0x8100 are called (fn 2, fn 4, fn 11); nothing is switched or written.

use moji_uredjaji::onboard::{self, LiveMouse};

#[test]
#[ignore]
fn real_mouse_profile_and_level_read_only() {
    let nodes = onboard::find_nodes(std::path::Path::new("/sys/class/hidraw"));
    println!("HID++ čvor miša: {nodes:?}");
    let mut m = onboard::open_real().expect("mouse opens");
    let live = m.read().expect("mouse answers");
    println!("Miš sada: profil {}, razina {}", live.profile + 1, live.level + 1);
}
