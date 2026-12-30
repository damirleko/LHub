//! A fake G733 receiver speaking HID++ 2.0, for tests and the demo mode. It answers 20-byte
//! long reports the way the real headset does and can imitate faults: switched off, no answer,
//! wrong answers, error replies and writes that do not stick.

use std::collections::VecDeque;
use std::io;
use std::time::Duration;

use crate::hidpp::HidTransport;

#[derive(Debug, Clone, Default)]
pub struct FakeFaults {
    /// Headset switched off, as the real G733 receiver behaved on 2026-12-29: feature lookups
    /// (index 0) are still answered, every feature call gets HID++ 2.0 error 0x05.
    pub off: bool,
    /// Variant: the receiver answers with a HID++ 1.0 error (0x8F) instead.
    pub off_hidpp10: bool,
    /// Nothing answers at all (timeout).
    pub silent: bool,
    /// Every reply comes with a wrong function/swid byte first (must be ignored → timeout).
    pub wrong_reply: bool,
    /// Writes are acknowledged but not stored.
    pub writes_ignored: bool,
    /// Feature IDs answered with a HID++ 2.0 error reply.
    pub error_on: Vec<u16>,
    /// A power event the headset sends by itself (software ID 0) before the reply.
    pub power_event: Option<[u8; 3]>,
}

pub struct FakeG733 {
    /// (feature id, index, version) — indexes deliberately unusual so hard-coding would fail.
    pub table: Vec<(u16, u8, u8)>,
    pub eq: [i8; 10],
    pub sidetone: u8,
    pub auto_off: u8,
    /// Reply of 0x1F20 function 0: millivolts (big-endian) and the state flag.
    pub power: [u8; 3],
    /// Per zone: (location, effect ids by slot, current slot, params)
    pub zones: Vec<(u16, Vec<u16>, u8, [u8; 10])>,
    /// Lights stored permanently (last write with persist byte 1), per zone.
    pub persisted: Vec<Option<(u8, [u8; 10])>>,
    pub faults: FakeFaults,
    /// Every report written by the app.
    pub sent: Vec<Vec<u8>>,
    replies: VecDeque<Vec<u8>>,
}

impl Default for FakeG733 {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeG733 {
    /// The person's headset as described on 2026-12-29: EQ all 0, sidetone 0, auto-off 30 min.
    pub fn new() -> Self {
        let effects = vec![0x0000, 0x0001, 0x000A, 0x0003];
        FakeG733 {
            table: vec![
                (0x0000, 0, 0),
                (0x0001, 1, 0),
                (0x0003, 2, 0),
                (0x1F20, 3, 2),
                (0x8070, 5, 0),
                (0x8010, 6, 0),
                (0x8300, 8, 0),
                (0x8310, 9, 0),
            ],
            eq: [0; 10],
            sidetone: 0,
            auto_off: 30,
            power: [0x0F, 0x3C, 0x01],
            zones: vec![
                (0x0002, effects.clone(), 1, [0x00, 0xB6, 0xFF, 0, 0, 0, 0, 0, 0, 0]),
                (0x0001, effects, 2, [0x00, 0xB6, 0xFF, 0x0F, 0xA0, 0, 100, 0, 0, 0]),
            ],
            persisted: vec![None, None],
            faults: FakeFaults::default(),
            sent: vec![],
            replies: VecDeque::new(),
        }
    }

    fn feature_at(&self, index: u8) -> Option<u16> {
        self.table.iter().find(|(_, i, _)| *i == index).map(|(id, _, _)| *id)
    }

    /// Requests sent to a feature, as (function, params).
    pub fn calls_to(&self, feature: u16) -> Vec<(u8, Vec<u8>)> {
        let Some(&(_, idx, _)) = self.table.iter().find(|(id, _, _)| *id == feature) else { return vec![] };
        self.sent
            .iter()
            .filter(|m| m[2] == idx)
            .map(|m| (m[3] >> 4, m[4..].to_vec()))
            .collect()
    }

    /// Root lookups (index 0, function 0) for a feature ID.
    pub fn lookups_of(&self, feature: u16) -> usize {
        self.sent
            .iter()
            .filter(|m| m[2] == 0 && m[3] >> 4 == 0 && m[4] == (feature >> 8) as u8 && m[5] == feature as u8)
            .count()
    }

    fn answer(&mut self, m: &[u8]) -> Result<Vec<u8>, u8> {
        let index = m[2];
        let func = m[3] >> 4;
        let p = &m[4..];
        let mut r = vec![0u8; 16];
        let feature = self.feature_at(index).ok_or(0x06u8)?;
        if self.faults.error_on.contains(&feature) {
            return Err(0x04);
        }
        let write = !self.faults.writes_ignored;
        match (feature, func) {
            (0x0000, 0) => {
                let id = u16::from_be_bytes([p[0], p[1]]);
                if let Some((_, i, v)) = self.table.iter().find(|(f, _, _)| *f == id) {
                    r[0] = *i;
                    r[2] = *v;
                }
            }
            (0x8310, 0) => {
                r[0] = 10;
                r[1] = 12;
                r[3] = (-12i8) as u8;
                r[4] = 12;
            }
            (0x8310, 1) => {
                let freqs = [32u16, 64, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
                let start = p[0] as usize;
                r[0] = p[0];
                for (k, f) in freqs.iter().skip(start).take(7).enumerate() {
                    r[1 + 2 * k..3 + 2 * k].copy_from_slice(&f.to_be_bytes());
                }
            }
            (0x8310, 2) => {
                for (k, g) in self.eq.iter().enumerate() {
                    r[k] = *g as u8;
                }
            }
            (0x8310, 3) => {
                if p[0] != 0x02 {
                    return Err(0x02);
                }
                if write {
                    for k in 0..10 {
                        self.eq[k] = p[1 + k] as i8;
                    }
                }
            }
            (0x8300, 0) => r[0] = self.sidetone,
            (0x8300, 1) => {
                if p[0] > 100 {
                    return Err(0x03);
                }
                if write {
                    self.sidetone = p[0];
                }
            }
            (0x1F20, 0) => r[..3].copy_from_slice(&self.power),
            (0x1F20, 1) => r[0] = self.auto_off,
            (0x1F20, 2) => {
                if write {
                    self.auto_off = p[0];
                }
            }
            (0x8070, 0) => {
                r[0] = self.zones.len() as u8;
                r[4] = 0x01; // zone effect readable
            }
            (0x8070, 1) => {
                let z = self.zones.get(p[0] as usize).ok_or(0x02u8)?;
                r[0] = p[0];
                r[1..3].copy_from_slice(&z.0.to_be_bytes());
                r[3] = z.1.len() as u8;
            }
            (0x8070, 2) => {
                let z = self.zones.get(p[0] as usize).ok_or(0x02u8)?;
                let id = z.1.get(p[1] as usize).ok_or(0x02u8)?;
                r[0] = p[0];
                r[1] = p[1];
                r[2..4].copy_from_slice(&id.to_be_bytes());
            }
            (0x8070, 0xE) => {
                let z = self.zones.get(p[0] as usize).ok_or(0x02u8)?;
                r[0] = p[0];
                r[1] = z.2;
                r[2..12].copy_from_slice(&z.3);
            }
            (0x8070, 3) => {
                let zi = p[0] as usize;
                let z = self.zones.get_mut(zi).ok_or(0x02u8)?;
                if p[1] as usize >= z.1.len() {
                    return Err(0x02);
                }
                let mut params = [0u8; 10];
                params.copy_from_slice(&p[2..12]);
                if write {
                    z.2 = p[1];
                    z.3 = params;
                    if p[12] == 1 {
                        self.persisted[zi] = Some((p[1], params));
                    }
                }
            }
            _ => return Err(0x07),
        }
        Ok(r)
    }
}

impl HidTransport for FakeG733 {
    fn write_report(&mut self, report: &[u8]) -> io::Result<()> {
        assert_eq!(report.len(), 20, "HID++ long report must be 20 bytes");
        assert_eq!(report[0], 0x11);
        assert_eq!(report[1], 0xFF);
        let swid = report[3] & 0x0F;
        assert!((1..=15).contains(&swid), "swid must be 1-15");
        self.sent.push(report.to_vec());
        if self.faults.silent {
            return Ok(());
        }
        let (index, fs) = (report[2], report[3]);
        if self.faults.wrong_reply {
            let mut bad = vec![0x11, 0xFF, index, fs ^ 0x01];
            bad.resize(20, 0);
            self.replies.push_back(bad);
            return Ok(());
        }
        if self.faults.off && index != 0 {
            let mut e = vec![0x11, 0xFF, 0xFF, index, fs, 0x05];
            e.resize(20, 0);
            self.replies.push_back(e);
            return Ok(());
        }
        if self.faults.off_hidpp10 {
            self.replies.push_back(vec![0x10, 0xFF, 0x8F, index, fs, 0x09, 0x00]);
            return Ok(());
        }
        // A notification that has nothing to do with the request comes first sometimes.
        if self.sent.len().is_multiple_of(3) {
            let mut n = vec![0x11, 0xFF, 0x03, 0x00];
            n.resize(20, 0);
            self.replies.push_back(n);
        }
        if let Some(event) = self.faults.power_event {
            let mut n = vec![0x11, 0xFF, index, 0x00];
            n.extend(event);
            n.resize(20, 0);
            self.replies.push_back(n);
        }
        let reply = match self.answer(report) {
            Ok(params) => {
                let mut r = vec![0x11, 0xFF, index, fs];
                r.extend(params);
                r
            }
            Err(code) => {
                let mut r = vec![0x11, 0xFF, 0xFF, index, fs, code];
                r.resize(20, 0);
                r
            }
        };
        self.replies.push_back(reply);
        Ok(())
    }

    fn read_report(&mut self, buf: &mut [u8], _timeout: Duration) -> io::Result<usize> {
        match self.replies.pop_front() {
            Some(r) => {
                buf[..r.len()].copy_from_slice(&r);
                Ok(r.len())
            }
            None => Ok(0),
        }
    }
}
