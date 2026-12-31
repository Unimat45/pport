//! Fires the timings: wakes up at every minute boundary (local time).

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Datelike, Local, NaiveDate, TimeZone, Timelike};

use crate::app::App;
use crate::model::{Moment, MonthDay};

pub fn local_now() -> Moment {
    moment(&Local::now())
}

pub fn moment<Tz: TimeZone>(t: &DateTime<Tz>) -> Moment {
    Moment {
        date: MonthDay::new(t.day() as u8, t.month() as u8),
        hour: t.hour() as u8,
        minute: t.minute() as u8,
    }
}

/// Time left until the next minute starts, plus a little margin so we wake
/// up just after it, not just before.
fn until_next_minute<Tz: TimeZone>(t: &DateTime<Tz>) -> Duration {
    let into = Duration::new(t.second() as u64, t.nanosecond().min(999_999_999));
    Duration::from_secs(60).saturating_sub(into) + Duration::from_millis(20)
}

/// Runs forever. Each minute is processed once: waking up late (machine
/// busy, clock adjusted) still handles the current minute, and waking up
/// twice in the same minute does nothing the second time. The minute the
/// server starts in is skipped, like the C version did.
pub async fn run(app: Arc<App>) {
    let mut last: Option<(NaiveDate, u32, u32)> = None;
    loop {
        let now = Local::now();
        let key = (now.date_naive(), now.hour(), now.minute());
        if last != Some(key) {
            if last.is_some() {
                app.run_minute(moment(&now));
            }
            last = Some(key);
        }
        tokio::time::sleep(until_next_minute(&now)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;

    #[test]
    fn sleeps_until_just_after_the_next_minute() {
        let t = Utc.with_ymd_and_hms(2026, 12, 30, 16, 29, 45).unwrap();
        assert_eq!(until_next_minute(&t), Duration::from_millis(15_020));
        let t = Utc.with_ymd_and_hms(2026, 12, 30, 16, 30, 0).unwrap();
        assert_eq!(until_next_minute(&t), Duration::from_millis(60_020));
        let m = moment(&t);
        assert_eq!((m.date, m.hour, m.minute), (MonthDay::new(30, 12), 16, 30));
    }
}
