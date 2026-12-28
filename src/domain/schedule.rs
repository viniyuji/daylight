use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

use super::Phase;

pub const DAY_SECONDS: u32 = 86_400;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct TimeOfDay(u16);

impl TimeOfDay {
    pub fn seconds(self) -> u32 {
        u32::from(self.0) * 60
    }

    pub fn hour(self) -> u16 {
        self.0 / 60
    }

    pub fn minute(self) -> u16 {
        self.0 % 60
    }
}

impl TryFrom<u16> for TimeOfDay {
    type Error = Error;

    fn try_from(minutes: u16) -> Result<Self> {
        if minutes < 24 * 60 {
            Ok(Self(minutes))
        } else {
            Err(Error::new("Time must be between 00:00 and 23:59"))
        }
    }
}

impl From<TimeOfDay> for u16 {
    fn from(time: TimeOfDay) -> Self {
        time.0
    }
}

impl FromStr for TimeOfDay {
    type Err = Error;

    fn from_str(time: &str) -> Result<Self> {
        let b = time.as_bytes();
        if let [a, b, b':', c, d] = b
            && [a, b, c, d].into_iter().all(|n| n.is_ascii_digit())
        {
            let pair = |x: u8, y: u8| u16::from(x - b'0') * 10 + u16::from(y - b'0');
            let hour = pair(*a, *b);
            let min = pair(*c, *d);
            if hour < 24 && min < 60 {
                return Ok(Self(hour * 60 + min));
            }
        }
        Err(Error::new("Enter a time from 00:00 to 23:59 (HH:MM)"))
    }
}

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}", self.hour(), self.minute())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Period {
    pub phase: Phase,
    pub start: TimeOfDay,
    pub duration: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Frame {
    Still(Phase),
    Fade {
        from: Phase,
        to: Phase,
        elapsed: u32,
        duration: u32,
    },
}

#[derive(Clone, Debug)]
pub struct Cycle {
    periods: [Period; 4],
    fade_seconds: u32,
}

impl Cycle {
    pub fn new(starts: [TimeOfDay; 4], fade_seconds: u32) -> Result<Self> {
        let mut phases = Phase::ALL;
        phases.sort_unstable_by_key(|phase| starts[phase.index()]);
        let mut periods = phases.map(|phase| Period {
            phase,
            start: starts[phase.index()],
            duration: 0,
        });

        for i in 0..periods.len() {
            let next = periods[(i + 1) % periods.len()];
            let mut end = next.start.seconds();
            if i + 1 == periods.len() {
                end += DAY_SECONDS;
            }
            let start = &mut periods[i];
            start.duration = end - start.start.seconds();
            if start.duration == 0 {
                return Err(Error::new(format!(
                    "{} and {} cannot start at the same time",
                    start.phase.label(),
                    next.phase.label()
                )));
            }
            if fade_seconds >= start.duration {
                return Err(Error::new(format!(
                    "The fade must be shorter than the interval from {} to {} ({} seconds)",
                    start.phase.label(),
                    next.phase.label(),
                    start.duration
                )));
            }
        }

        Ok(Self {
            periods,
            fade_seconds,
        })
    }

    pub fn periods(&self) -> &[Period; 4] {
        &self.periods
    }

    pub fn fade_seconds(&self) -> u32 {
        self.fade_seconds
    }

    pub fn frame_at(&self, wall_seconds: u32) -> Frame {
        let mut elapsed = (wall_seconds % DAY_SECONDS + DAY_SECONDS
            - self.periods[0].start.seconds())
            % DAY_SECONDS;

        for (i, period) in self.periods.iter().enumerate() {
            if elapsed >= period.duration {
                elapsed -= period.duration;
                continue;
            }
            let still = period.duration - self.fade_seconds;
            return if elapsed < still {
                Frame::Still(period.phase)
            } else {
                Frame::Fade {
                    from: period.phase,
                    to: self.periods[(i + 1) % self.periods.len()].phase,
                    elapsed: elapsed - still,
                    duration: self.fade_seconds,
                }
            };
        }

        unreachable!("valid periods partition the day")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cycle(fade: u32) -> Result<Cycle> {
        Cycle::new(
            ["05:30", "07:00", "17:30", "19:00"].map(|s| s.parse().unwrap()),
            fade,
        )
    }

    #[test]
    fn parses_only_civil_minutes() {
        for invalid in [
            "7:00", "24:00", "10:60", "00:000", " 12:00", "Ⅳ:00", "-1:23",
        ] {
            assert!(invalid.parse::<TimeOfDay>().is_err(), "{invalid}");
        }
        assert_eq!("23:59".parse::<TimeOfDay>().unwrap().seconds(), 86_340);
        assert_eq!("00:00".parse::<TimeOfDay>().unwrap().to_string(), "00:00");
    }

    #[test]
    fn fade_ends_at_boundary_and_night_wraps() {
        let cycle = cycle(120).unwrap();
        assert_eq!(
            cycle.periods.map(|p| p.duration),
            [5400, 37800, 5400, 37800]
        );
        assert_eq!(cycle.frame_at(0), Frame::Still(Phase::Night));
        assert_eq!(
            cycle.frame_at(19_740),
            Frame::Fade {
                from: Phase::Night,
                to: Phase::Dawn,
                elapsed: 60,
                duration: 120
            }
        );
        assert_eq!(cycle.frame_at(19_800), Frame::Still(Phase::Dawn));
    }

    #[test]
    fn sorts_arbitrary_order_and_rejects_overlap_across_midnight() {
        let starts = ["00:10", "08:00", "17:30", "23:59"].map(|s| s.parse().unwrap());
        assert!(Cycle::new(starts, 660).is_err());
        let reordered = [starts[2], starts[0], starts[3], starts[1]];
        let cycle = Cycle::new(reordered, 659).unwrap();
        assert_eq!(cycle.periods[0].phase, Phase::Day);
        assert_eq!(
            cycle.periods.iter().map(|p| p.duration).sum::<u32>(),
            DAY_SECONDS
        );
        assert!(Cycle::new([starts[0]; 4], 0).is_err());
    }
}
