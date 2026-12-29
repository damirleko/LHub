//! Read-only check against the real G733: prints what `g733::read_state` reads.
//! Uses only read functions (root lookup, 0x8310 fn0-2, 0x8300 fn0, 0x1F20 fn1, 0x8070 fn0/1/2/E).
fn main() {
    use moji_uredjaji::g733;
    println!("hidraw: {:?}", moji_uredjaji::hidpp::find_hidraw(g733::VENDOR_ID, g733::PRODUCT_ID));
    let mut h = match g733::open_real() {
        Ok(h) => h,
        Err(e) => {
            println!("{}", e.text());
            return;
        }
    };
    match g733::read_state(&mut h) {
        Ok(s) => println!("{s:#?}"),
        Err(e) => println!("{}", e.text()),
    }
}
