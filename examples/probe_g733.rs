//! Read-only probe: only the root feature lookup (index 0, function 0) and sidetone read (fn0).
fn main() {
    use moji_uredjaji::{g733, hidpp};
    let mut h = g733::open_real().map_err(|e| e.text()).unwrap();
    println!("lookup 0x8300: {:?}", h.feature(hidpp::FEATURE_SIDETONE));
    println!("sidetone fn0: {:?}", g733::read_sidetone(&mut h));
}
