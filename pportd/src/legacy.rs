//! Reader for the binary config written by the C version of pportd.
//!
//! v1: 8 pins, nothing before them.
//! v2: `[2][enabled_pins]` then 8 pins (`enabled_pins` bit i = pin i+2).
//!
//! A pin is `[state][label bytes][0]`, then timings of 7 bytes
//! `[first_day][first_month][last_day][last_month][hour][minute][state]`,
//! ended by `[0][0]` (a real timing never starts with day 0).

use crate::model::{MonthDay, Port, Timing};

/// Read a legacy config. Timings that make no sense are skipped (and
/// reported in the returned warnings); a truncated or garbled file is an error.
pub fn parse(data: &[u8]) -> Result<(Port, Vec<String>), String> {
    let mut r = Reader { data, pos: 0 };
    let mut warnings = Vec::new();
    let mut port = Port::default();

    let first = *data.first().ok_or("file is empty")?;
    let enabled = match first {
        0 | 1 => 0xFF, // v1: this byte is already pin 2's state
        2 => {
            r.pos = 1; // skip the version
            r.byte()?
        }
        v => return Err(format!("unknown legacy config version {v}")),
    };

    for (i, pin) in port.pins.iter_mut().enumerate() {
        pin.enabled = enabled & (1 << i) != 0;
        pin.state = r.byte()? != 0;
        pin.set_label(&decode_label(r.label()?));

        let mut timings = Vec::new();
        while r.peek2()? != [0, 0] {
            let b = r.take(7)?;
            let t = Timing {
                from: MonthDay::new(b[0], b[1]),
                to: MonthDay::new(b[2], b[3]),
                hour: b[4],
                minute: b[5],
                state: b[6] != 0,
            };
            match t.validate() {
                Ok(()) => timings.push(t),
                Err(e) => warnings.push(format!("pin {}: skipped timing {b:?}: {e}", pin.pin)),
            }
        }
        r.take(2)?;
        pin.set_timings(timings).expect("timings were validated");
    }

    if r.pos != data.len() {
        warnings.push(format!(
            "ignored {} extra bytes at the end of the file",
            data.len() - r.pos
        ));
    }
    Ok((port, warnings))
}

/// The old UI sent one byte per character (Latin-1), but accept UTF-8 too.
fn decode_label(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.pos + n;
        let s = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| format!("file ends too early (at byte {})", self.data.len()))?;
        self.pos = end;
        Ok(s)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn peek2(&self) -> Result<[u8; 2], String> {
        match self.data.get(self.pos..self.pos + 2) {
            Some(s) => Ok([s[0], s[1]]),
            None => Err(format!("file ends too early (at byte {})", self.data.len())),
        }
    }

    /// Bytes up to the next 0, consuming the 0.
    fn label(&mut self) -> Result<&'a [u8], String> {
        let rest = &self.data[self.pos..];
        let len = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or("file ends inside a label")?;
        self.pos += len + 1;
        Ok(&rest[..len])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REAL: &[u8] = include_bytes!("../tests/fixtures/real-v2.cfg");

    fn timing(fd: u8, fm: u8, td: u8, tm: u8, hour: u8, minute: u8, state: bool) -> Timing {
        Timing {
            from: MonthDay::new(fd, fm),
            to: MonthDay::new(td, tm),
            hour,
            minute,
            state,
        }
    }

    #[test]
    fn real_v2_file() {
        let (port, warnings) = parse(REAL).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");

        let p2 = port.pin(2).unwrap();
        assert!(p2.enabled);
        assert!(p2.state);
        assert_eq!(p2.label, "Lumière Noël");
        assert_eq!(
            p2.timings,
            [
                timing(15, 11, 31, 12, 16, 30, true),
                timing(1, 1, 17, 1, 17, 0, true),
                timing(15, 11, 31, 12, 23, 0, false),
                timing(1, 1, 17, 1, 23, 0, false),
            ]
        );

        let p3 = port.pin(3).unwrap();
        assert!(p3.enabled);
        assert!(!p3.state);
        assert_eq!(p3.label, "Barbecue");
        assert_eq!(
            p3.timings,
            [
                timing(22, 5, 15, 10, 8, 30, true),
                timing(22, 5, 15, 10, 21, 30, false),
            ]
        );

        for n in 4..=9 {
            let p = port.pin(n).unwrap();
            assert!(!p.enabled);
            assert!(!p.state);
            assert_eq!(p.label, format!("Pin {n}"));
            assert!(p.timings.is_empty());
        }
    }

    #[test]
    fn v1_is_v2_without_header() {
        let (v1, _) = parse(&REAL[2..]).unwrap();
        let (v2, _) = parse(REAL).unwrap();
        assert!(v1.pins.iter().all(|p| p.enabled));
        for (a, b) in v1.pins.iter().zip(&v2.pins) {
            assert_eq!(
                (&a.label, a.state, &a.timings),
                (&b.label, b.state, &b.timings)
            );
        }
    }

    #[test]
    fn survives_a_round_trip_through_json() {
        let (port, _) = parse(REAL).unwrap();
        assert_eq!(Port::from_json(&port.to_json_pretty()).unwrap(), port);
    }

    #[test]
    fn utf8_labels_are_kept() {
        let mut data = vec![2, 0xFF];
        for n in 2..=9 {
            data.push(0);
            data.extend_from_slice(format!("Pièce {n}").as_bytes());
            data.extend_from_slice(&[0, 0, 0]);
        }
        let (port, _) = parse(&data).unwrap();
        assert_eq!(port.pin(5).unwrap().label, "Pièce 5");
    }

    #[test]
    fn every_truncation_is_an_error_not_a_crash() {
        for len in 0..REAL.len() {
            assert!(parse(&REAL[..len]).is_err(), "length {len} was accepted");
        }
    }

    #[test]
    fn unknown_version_and_bad_timings() {
        assert!(parse(&[3, 0xFF]).is_err());

        let mut data = vec![2, 0xFF, 0, b'A', 0];
        data.extend_from_slice(&[31, 2, 31, 12, 8, 0, 1]); // Feb 31
        data.extend_from_slice(&[1, 1, 31, 12, 8, 0, 1]);
        data.extend_from_slice(&[0, 0]);
        for _ in 3..=9 {
            data.extend_from_slice(&[0, b'x', 0, 0, 0]);
        }
        data.push(42);
        let (port, warnings) = parse(&data).unwrap();
        assert_eq!(port.pin(2).unwrap().timings.len(), 1);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
    }
}
