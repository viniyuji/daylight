use crate::{Error, Result, application::ports::Clock, domain::TimeOfDay};
use glib::{DateTime, TimeType, TimeZone};

use super::slideshow::Anchor;

pub struct LocalClock;

impl Clock for LocalClock {
    fn anchor(&self, start: TimeOfDay) -> Result<(Anchor, i32)> {
        let zone = TimeZone::local();
        choose_anchor(&zone, &DateTime::now(&zone).map_err(clock_error)?, start)
    }

    fn offset(&self) -> Result<i32> {
        Ok(offset(&DateTime::now_local().map_err(clock_error)?))
    }
}

pub fn seconds_now() -> Result<u32> {
    let now = DateTime::now_local().map_err(clock_error)?;
    Ok((now.hour() * 3600 + now.minute() * 60 + now.second()) as u32)
}

fn clock_error(error: glib::BoolError) -> Error {
    Error::new(error.to_string()).context("Could not read the local clock")
}

fn offset(time: &DateTime) -> i32 {
    (time.utc_offset().as_microseconds() / 1_000_000) as i32
}

fn choose_anchor(zone: &TimeZone, now: &DateTime, start: TimeOfDay) -> Result<(Anchor, i32)> {
    let wanted = offset(now);
    // Use UTC here solely to encode the candidate *wall time* for find_interval.
    // If both interpretations differ, the hour occurs twice; a negative interval
    // indicates it does not occur at all.
    for delta in [0].into_iter().chain((1..=7).flat_map(|d| [-d, d])) {
        let date = now.add_days(delta).map_err(clock_error)?;
        let (year, month, day) = (date.year(), date.month(), date.day_of_month());
        let (hour, minute) = (start.hour().into(), start.minute().into());
        let naive = DateTime::from_utc(year, month, day, hour, minute, 0.0).map_err(clock_error)?;
        let standard = zone.find_interval(TimeType::Standard, naive.to_unix());
        let daylight = zone.find_interval(TimeType::Daylight, naive.to_unix());
        if standard >= 0 && standard == daylight && zone.offset(standard) == wanted {
            return Ok((
                Anchor {
                    year,
                    month,
                    day,
                    hour,
                    minute,
                    second: 0,
                },
                wanted,
            ));
        }
    }
    Err(Error::new(
        "Could not find an unambiguous date for the first period in the current time zone",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_anchor_off_nonexistent_spring_hour() {
        let zone = TimeZone::from_identifier(Some("America/New_York")).unwrap();
        let now = DateTime::new(&zone, 2026, 3, 8, 8, 0, 0.0).unwrap();
        let (anchor, offset) = choose_anchor(&zone, &now, "02:30".parse().unwrap()).unwrap();
        assert_eq!(
            (anchor.month, anchor.day, anchor.hour, anchor.minute, offset),
            (3, 9, 2, 30, -14_400)
        );
    }

    #[test]
    fn moves_anchor_off_repeated_autumn_hour() {
        let zone = TimeZone::from_identifier(Some("America/New_York")).unwrap();
        let now = DateTime::new(&zone, 2026, 11, 1, 23, 0, 0.0).unwrap();
        let (anchor, offset) = choose_anchor(&zone, &now, "01:30".parse().unwrap()).unwrap();
        assert_eq!(
            (anchor.month, anchor.day, anchor.hour, anchor.minute, offset),
            (11, 2, 1, 30, -18_000)
        );
    }
}
