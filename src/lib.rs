//! LHub - library part (device backends, editing, backup and labels), kept free of GTK
//! so it can be tested with fake devices.
//!
//! Macros already on the mouse are read, shown, backed up and restored, but there is no macro
//! editor. The G733 is driven over HID++ 2.0 (`hidpp`, `g733`); its battery still comes from
//! headsetcontrol (`headset`). Planned, not implemented yet: per-game profiles ("Profili" tab).

pub mod art;
pub mod backup;
pub mod confirm;
pub mod edit;
pub mod fake;
pub mod fake_g733;
pub mod g733;
pub mod headset;
pub mod hidpp;
pub mod keys;
pub mod labels;
pub mod levels;
pub mod mic;
pub mod mic_button;
pub mod mic_live;
pub mod mouse;
pub mod onboard;
pub mod watch;
