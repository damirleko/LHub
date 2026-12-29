//! headsetcontrol is now only used to read the battery. Sidetone and lighting moved to HID++
//! (tests in g733_hidpp.rs). This checks that nothing but the status read is ever run.

use std::cell::RefCell;

use moji_uredjaji::headset::{self, CmdOutput, CommandRunner};

struct Recorder(RefCell<Vec<Vec<String>>>);

impl CommandRunner for Recorder {
    fn run(&self, program: &str, args: &[&str]) -> std::io::Result<CmdOutput> {
        let mut c = vec![program.to_string()];
        c.extend(args.iter().map(|a| a.to_string()));
        self.0.borrow_mut().push(c);
        Ok(CmdOutput {
            success: true,
            stdout: r#"{"device_count":1,"devices":[{"id_vendor":"0x046d","id_product":"0x0ab5",
                "capabilities_str":["sidetone","battery","lights"],"battery":{"status":"BATTERY_AVAILABLE","level":67}}]}"#
                .into(),
            stderr: String::new(),
        })
    }
}

#[test]
fn headsetcontrol_only_reads_status() {
    let r = Recorder(RefCell::new(vec![]));
    let _ = headset::read_headset(&r);
    assert_eq!(*r.0.borrow(), vec![vec!["headsetcontrol".to_string(), "-o".into(), "json".into()]]);
}
