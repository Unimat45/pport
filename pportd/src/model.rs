//! The parallel port: 8 pins (physical pins 2-9), each with a state, a label
//! and a list of timings. This is also exactly what is stored in the config
//! file and sent to clients.

use serde::{Deserialize, Serialize};

/// Format version of the JSON config. The legacy binary formats were 1 and 2.
pub const CONFIG_VERSION: u32 = 3;
/// Physical number of the first data pin (D0).
pub const FIRST_PIN: u8 = 2;
/// Physical number of the last data pin (D7).
pub const LAST_PIN: u8 = 9;
/// Maximum label length, in characters.
pub const MAX_LABEL: usize = 64;

const DAYS_IN_MONTH: [u8; 12] = [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

/// A day of the year, without the year.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MonthDay {
    pub day: u8,
    pub month: u8,
}

impl MonthDay {
    pub fn new(day: u8, month: u8) -> Self {
        Self { day, month }
    }

    /// Feb 29 is accepted, so a range can include it on leap years.
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=12).contains(&self.month) {
            return Err(format!("invalid month {}", self.month));
        }
        let max = DAYS_IN_MONTH[self.month as usize - 1];
        if !(1..=max).contains(&self.day) {
            return Err(format!("invalid day {} for month {}", self.day, self.month));
        }
        Ok(())
    }

    fn key(&self) -> u16 {
        self.month as u16 * 32 + self.day as u16
    }
}

impl std::fmt::Display for MonthDay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:02}/{:02}", self.day, self.month)
    }
}

/// "Between `from` and `to` (inclusive), at `hour:minute`, set the pin to `state`."
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Timing {
    pub from: MonthDay,
    pub to: MonthDay,
    pub hour: u8,
    pub minute: u8,
    pub state: bool,
}

impl Timing {
    pub fn validate(&self) -> Result<(), String> {
        self.from.validate()?;
        self.to.validate()?;
        if self.hour > 23 {
            return Err(format!("invalid hour {}", self.hour));
        }
        if self.minute > 59 {
            return Err(format!("invalid minute {}", self.minute));
        }
        Ok(())
    }

    /// Minutes since midnight. Timings are kept sorted on this.
    pub fn time_key(&self) -> u16 {
        self.hour as u16 * 60 + self.minute as u16
    }

    /// Is `date` inside the range? A range whose start is after its end
    /// wraps around New Year (Dec 1 -> Feb 28).
    pub fn active_on(&self, date: MonthDay) -> bool {
        let (d, f, t) = (date.key(), self.from.key(), self.to.key());
        if f <= t {
            d >= f && d <= t
        } else {
            d >= f || d <= t
        }
    }
}

impl std::fmt::Display for Timing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} - {} {:02}:{:02} {}",
            self.from,
            self.to,
            self.hour,
            self.minute,
            on_off(self.state)
        )
    }
}

pub fn on_off(state: bool) -> &'static str {
    if state { "ON" } else { "OFF" }
}

/// A moment, as seen by the scheduler (local time).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    pub date: MonthDay,
    pub hour: u8,
    pub minute: u8,
}

impl Moment {
    fn time_key(&self) -> u16 {
        self.hour as u16 * 60 + self.minute as u16
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub pin: u8,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub state: bool,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub timings: Vec<Timing>,
}

fn yes() -> bool {
    true
}

impl Pin {
    pub fn new(pin: u8) -> Self {
        Self {
            pin,
            enabled: true,
            state: false,
            label: format!("Pin {pin}"),
            timings: Vec::new(),
        }
    }

    pub fn set_label(&mut self, label: &str) {
        self.label = label.chars().take(MAX_LABEL).collect();
    }

    /// Insert keeping the list sorted by time; a timing at the same time as
    /// existing ones goes after them.
    pub fn add_timing(&mut self, timing: Timing) -> Result<(), String> {
        timing.validate()?;
        let pos = self
            .timings
            .partition_point(|t| t.time_key() <= timing.time_key());
        self.timings.insert(pos, timing);
        Ok(())
    }

    /// Remove the first timing equal to `timing`. Returns false if none matched.
    pub fn remove_timing(&mut self, timing: &Timing) -> bool {
        match self.timings.iter().position(|t| t == timing) {
            Some(i) => {
                self.timings.remove(i);
                true
            }
            None => false,
        }
    }

    /// Replace all timings. Nothing changes if one of them is invalid.
    pub fn set_timings(&mut self, timings: Vec<Timing>) -> Result<(), String> {
        for t in &timings {
            t.validate()?;
        }
        let mut timings = timings;
        // Stable sort: same-time timings keep the order they were given in.
        timings.sort_by_key(Timing::time_key);
        self.timings = timings;
        Ok(())
    }

    /// Timings that must fire at this exact minute, in order.
    pub fn due(&self, now: Moment) -> impl Iterator<Item = &Timing> {
        let key = now.time_key();
        let start = self.timings.partition_point(|t| t.time_key() < key);
        self.timings[start..]
            .iter()
            .take_while(move |t| t.time_key() == key)
            .filter(move |t| t.active_on(now.date))
    }

    /// The next timing that will fire today (the current minute included).
    pub fn next_trigger(&self, now: Moment) -> Option<&Timing> {
        let start = self
            .timings
            .partition_point(|t| t.time_key() < now.time_key());
        self.timings[start..].iter().find(|t| t.active_on(now.date))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Port {
    pub version: u32,
    pub pins: Vec<Pin>,
}

impl Default for Port {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            pins: (FIRST_PIN..=LAST_PIN).map(Pin::new).collect(),
        }
    }
}

impl Port {
    /// Parse and check a JSON config.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let port: Port = serde_json::from_str(text).map_err(|e| e.to_string())?;
        port.normalized()
    }

    pub fn to_json_pretty(&self) -> String {
        serde_json::to_string_pretty(self).expect("port always serializes")
    }

    /// Check a port that came from outside: exactly pins 2-9 once each,
    /// valid timings. Pins are put in order, timings sorted, labels capped.
    pub fn normalized(self) -> Result<Self, String> {
        if self.version != CONFIG_VERSION {
            return Err(format!(
                "unsupported config version {} (expected {CONFIG_VERSION})",
                self.version
            ));
        }
        let mut out = Port::default();
        let mut seen = [false; 8];
        for pin in self.pins {
            let idx = Port::index(pin.pin)?;
            if seen[idx] {
                return Err(format!("pin {} appears twice", pin.pin));
            }
            seen[idx] = true;
            let slot = &mut out.pins[idx];
            slot.enabled = pin.enabled;
            slot.state = pin.state;
            slot.set_label(&pin.label);
            slot.set_timings(pin.timings)
                .map_err(|e| format!("pin {}: {e}", pin.pin))?;
        }
        Ok(out)
    }

    fn index(pin: u8) -> Result<usize, String> {
        if (FIRST_PIN..=LAST_PIN).contains(&pin) {
            Ok((pin - FIRST_PIN) as usize)
        } else {
            Err(format!(
                "pin must be between {FIRST_PIN} and {LAST_PIN}, got {pin}"
            ))
        }
    }

    pub fn pin(&self, pin: u8) -> Result<&Pin, String> {
        Ok(&self.pins[Port::index(pin)?])
    }

    pub fn pin_mut(&mut self, pin: u8) -> Result<&mut Pin, String> {
        Ok(&mut self.pins[Port::index(pin)?])
    }

    /// The byte written to the port's data register: bit 0 = pin 2.
    pub fn value(&self) -> u8 {
        self.pins
            .iter()
            .enumerate()
            .fold(0, |v, (i, p)| v | ((p.state as u8) << i))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(fd: u8, fm: u8, td: u8, tm: u8, hour: u8, minute: u8, state: bool) -> Timing {
        Timing {
            from: MonthDay::new(fd, fm),
            to: MonthDay::new(td, tm),
            hour,
            minute,
            state,
        }
    }

    fn at(day: u8, month: u8, hour: u8, minute: u8) -> Moment {
        Moment {
            date: MonthDay::new(day, month),
            hour,
            minute,
        }
    }

    #[test]
    fn date_ranges() {
        let summer = t(22, 5, 15, 10, 8, 30, true);
        assert!(summer.active_on(MonthDay::new(22, 5)));
        assert!(summer.active_on(MonthDay::new(15, 10)));
        assert!(summer.active_on(MonthDay::new(1, 7)));
        assert!(!summer.active_on(MonthDay::new(21, 5)));
        assert!(!summer.active_on(MonthDay::new(16, 10)));

        let one_day = t(25, 12, 25, 12, 0, 0, true);
        assert!(one_day.active_on(MonthDay::new(25, 12)));
        assert!(!one_day.active_on(MonthDay::new(24, 12)));
    }

    #[test]
    fn date_range_across_new_year() {
        let xmas = t(15, 11, 17, 1, 16, 30, true);
        assert!(xmas.active_on(MonthDay::new(15, 11)));
        assert!(xmas.active_on(MonthDay::new(31, 12)));
        assert!(xmas.active_on(MonthDay::new(1, 1)));
        assert!(xmas.active_on(MonthDay::new(17, 1)));
        assert!(!xmas.active_on(MonthDay::new(18, 1)));
        assert!(!xmas.active_on(MonthDay::new(14, 11)));
        assert!(!xmas.active_on(MonthDay::new(1, 7)));
    }

    #[test]
    fn validation() {
        assert!(t(29, 2, 31, 12, 23, 59, true).validate().is_ok());
        assert!(t(30, 2, 31, 12, 0, 0, true).validate().is_err());
        assert!(t(31, 4, 31, 12, 0, 0, true).validate().is_err());
        assert!(t(0, 1, 31, 12, 0, 0, true).validate().is_err());
        assert!(t(1, 13, 31, 12, 0, 0, true).validate().is_err());
        assert!(t(1, 1, 31, 12, 24, 0, true).validate().is_err());
        assert!(t(1, 1, 31, 12, 0, 60, true).validate().is_err());
    }

    #[test]
    fn timings_stay_sorted_and_same_time_keeps_insert_order() {
        let mut p = Pin::new(2);
        p.add_timing(t(1, 1, 31, 12, 23, 0, false)).unwrap();
        p.add_timing(t(1, 1, 31, 12, 8, 0, true)).unwrap();
        p.add_timing(t(1, 1, 31, 12, 23, 0, true)).unwrap();
        p.add_timing(t(1, 1, 31, 12, 12, 15, true)).unwrap();
        let keys: Vec<_> = p
            .timings
            .iter()
            .map(|t| (t.hour, t.minute, t.state))
            .collect();
        assert_eq!(
            keys,
            [(8, 0, true), (12, 15, true), (23, 0, false), (23, 0, true)]
        );
        assert!(p.add_timing(t(1, 1, 31, 12, 25, 0, true)).is_err());
        assert_eq!(p.timings.len(), 4);
    }

    #[test]
    fn remove_and_replace() {
        let mut p = Pin::new(2);
        let a = t(1, 1, 31, 12, 8, 0, true);
        let b = t(1, 1, 31, 12, 9, 0, true);
        p.add_timing(a).unwrap();
        p.add_timing(a).unwrap();
        p.add_timing(b).unwrap();
        assert!(p.remove_timing(&a));
        assert_eq!(p.timings, [a, b]);
        assert!(!p.remove_timing(&t(2, 1, 31, 12, 8, 0, true)));

        // An invalid list changes nothing.
        assert!(
            p.set_timings(vec![b, t(1, 1, 31, 12, 99, 0, true)])
                .is_err()
        );
        assert_eq!(p.timings, [a, b]);
        p.set_timings(vec![b, a]).unwrap();
        assert_eq!(p.timings, [a, b]);
    }

    #[test]
    fn due_timings() {
        let mut p = Pin::new(2);
        let morning = t(1, 1, 31, 12, 8, 0, true);
        let summer_only = t(1, 6, 31, 8, 8, 0, false);
        let evening = t(1, 1, 31, 12, 20, 0, false);
        p.set_timings(vec![morning, summer_only, evening]).unwrap();

        let due: Vec<_> = p.due(at(10, 1, 8, 0)).copied().collect();
        assert_eq!(due, [morning]);
        let due: Vec<_> = p.due(at(10, 7, 8, 0)).copied().collect();
        assert_eq!(due, [morning, summer_only]);
        assert_eq!(p.due(at(10, 7, 8, 1)).count(), 0);
        assert_eq!(p.due(at(10, 7, 20, 0)).count(), 1);
        assert_eq!(Pin::new(3).due(at(10, 7, 20, 0)).count(), 0);
    }

    #[test]
    fn next_trigger_is_today_only() {
        let mut p = Pin::new(2);
        let morning = t(1, 1, 31, 12, 8, 0, true);
        let summer_evening = t(1, 6, 31, 8, 20, 0, false);
        p.set_timings(vec![morning, summer_evening]).unwrap();

        assert_eq!(p.next_trigger(at(1, 1, 7, 59)), Some(&morning));
        assert_eq!(p.next_trigger(at(1, 1, 8, 0)), Some(&morning));
        assert_eq!(p.next_trigger(at(1, 1, 8, 1)), None);
        assert_eq!(p.next_trigger(at(1, 7, 8, 1)), Some(&summer_evening));
        assert_eq!(Pin::new(3).next_trigger(at(1, 7, 8, 1)), None);
    }

    #[test]
    fn port_value_and_pin_lookup() {
        let mut port = Port::default();
        assert_eq!(port.value(), 0);
        port.pin_mut(2).unwrap().state = true;
        port.pin_mut(9).unwrap().state = true;
        assert_eq!(port.value(), 0b1000_0001);
        assert!(port.pin(1).is_err());
        assert!(port.pin(10).is_err());
    }

    #[test]
    fn labels_are_capped_on_characters() {
        let mut p = Pin::new(2);
        p.set_label(&"é".repeat(100));
        assert_eq!(p.label.chars().count(), MAX_LABEL);
    }

    #[test]
    fn json_round_trip_and_checks() {
        let mut port = Port::default();
        port.pin_mut(3).unwrap().set_label("Barbecue");
        port.pin_mut(3).unwrap().enabled = false;
        port.pin_mut(3)
            .unwrap()
            .add_timing(t(22, 5, 15, 10, 8, 30, true))
            .unwrap();
        let back = Port::from_json(&port.to_json_pretty()).unwrap();
        assert_eq!(back, port);

        // Pins may come in any order, missing pins get defaults.
        let p = Port::from_json(r#"{"version":3,"pins":[{"pin":9,"label":"Last","state":true}]}"#)
            .unwrap();
        assert_eq!(p.pins.len(), 8);
        assert_eq!(p.pin(9).unwrap().label, "Last");
        assert!(p.pin(9).unwrap().state);
        assert_eq!(p.pin(2).unwrap().label, "Pin 2");

        assert!(Port::from_json(r#"{"version":3,"pins":[{"pin":1}]}"#).is_err());
        assert!(Port::from_json(r#"{"version":3,"pins":[{"pin":2},{"pin":2}]}"#).is_err());
        assert!(Port::from_json(r#"{"version":2,"pins":[]}"#).is_err());
        assert!(Port::from_json("not json").is_err());
    }
}
