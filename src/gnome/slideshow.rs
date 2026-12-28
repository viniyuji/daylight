use crate::{
    Error, Result,
    domain::{Cycle, DAY_SECONDS, TimeOfDay},
};
use quick_xml::{
    Reader, Writer,
    events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event},
};
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}

impl Anchor {
    pub(crate) fn time_of_day(self) -> Result<TimeOfDay> {
        if !(0..24).contains(&self.hour) || !(0..60).contains(&self.minute) || self.second != 0 {
            return Err(Error::new("Invalid slideshow start time"));
        }
        TimeOfDay::try_from((self.hour * 60 + self.minute) as u16)
    }
}

#[derive(Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wallpaper {
    starttime: Anchor,
    #[serde(rename = "$value")]
    segments: Vec<Segment>,
}

#[derive(Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Segment {
    Static {
        duration: u32,
        file: String,
    },
    Transition {
        #[serde(rename = "@type")]
        style: String,
        duration: u32,
        from: String,
        to: String,
    },
}

impl Segment {
    fn duration(&self) -> u32 {
        match self {
            Self::Static { duration, .. } | Self::Transition { duration, .. } => *duration,
        }
    }
}

pub fn render(
    cycle: &Cycle,
    anchor: Anchor,
    images: &[PathBuf; 4],
    assets_root: &Path,
) -> Result<Vec<u8>> {
    if anchor.time_of_day()? != cycle.periods()[0].start {
        return Err(Error::new(
            "The slideshow anchor does not match the first period",
        ));
    }

    let root = assets_root.canonicalize()?;
    let paths = images
        .iter()
        .map(|path| managed_path(path, &root))
        .collect::<Result<Vec<_>>>()?;
    let mut segments = Vec::new();
    for (i, period) in cycle.periods().iter().enumerate() {
        let file = &paths[period.phase.index()];
        let next = cycle.periods()[(i + 1) % cycle.periods().len()].phase;
        let to = &paths[next.index()];
        let mut still = period.duration - cycle.fade_seconds();
        while still > 63 {
            // The suffix is longer than the Shell's nominal polling interval for the prefix.
            let tail = 1 + still.div_ceil(63);
            segments.push(Segment::Static {
                duration: still - tail,
                file: file.clone(),
            });
            still = tail;
        }
        segments.push(Segment::Static {
            duration: still,
            file: file.clone(),
        });
        if cycle.fade_seconds() > 0 {
            segments.push(Segment::Transition {
                style: "overlay".into(),
                duration: cycle.fade_seconds(),
                from: file.clone(),
                to: to.clone(),
            });
        }
    }

    encode(&Wallpaper {
        starttime: anchor,
        segments,
    })
}

pub(crate) fn reanchor(
    xml: &[u8],
    previous: Anchor,
    anchor: Anchor,
    assets_root: &Path,
) -> Result<Vec<u8>> {
    let mut slideshow = decode(xml)?;
    if slideshow.starttime != previous || anchor.time_of_day()? != previous.time_of_day()? {
        return Err(Error::new(
            "The applied slideshow start time does not match",
        ));
    }
    let root = assets_root.canonicalize()?;
    for segment in &slideshow.segments {
        // The decoder checks that transition paths match the adjacent static images.
        if let Segment::Static { file, .. } = segment {
            managed_path(Path::new(file), &root)?;
        }
    }
    slideshow.starttime = anchor;
    encode(&slideshow)
}

fn encode(slideshow: &Wallpaper) -> Result<Vec<u8>> {
    let anchor = slideshow.starttime;
    let mut writer = Writer::new_with_indent(Vec::new(), ' ', 2);
    writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;
    writer.write_event(Event::Start(BytesStart::new("background")))?;
    writer.write_event(Event::Start(BytesStart::new("starttime")))?;
    for (key, value) in [
        ("year", anchor.year),
        ("month", anchor.month),
        ("day", anchor.day),
        ("hour", anchor.hour),
        ("minute", anchor.minute),
        ("second", anchor.second),
    ] {
        text(&mut writer, key, &value.to_string())?;
    }
    writer.write_event(Event::End(BytesEnd::new("starttime")))?;
    for segment in &slideshow.segments {
        match segment {
            Segment::Static { duration, file } => {
                writer.write_event(Event::Start(BytesStart::new("static")))?;
                text(&mut writer, "duration", &duration.to_string())?;
                text(&mut writer, "file", file)?;
                writer.write_event(Event::End(BytesEnd::new("static")))?;
            }
            Segment::Transition {
                style,
                duration,
                from,
                to,
            } => {
                let mut start = BytesStart::new("transition");
                start.push_attribute(("type", style.as_str()));
                writer.write_event(Event::Start(start))?;
                text(&mut writer, "duration", &duration.to_string())?;
                text(&mut writer, "from", from)?;
                text(&mut writer, "to", to)?;
                writer.write_event(Event::End(BytesEnd::new("transition")))?;
            }
        }
    }
    writer.write_event(Event::End(BytesEnd::new("background")))?;
    let mut xml = writer.into_inner();
    xml.push(b'\n');
    if &decode(&xml)? != slideshow {
        return Err(Error::new("The generated slideshow did not round-trip"));
    }
    Ok(xml)
}

fn text(writer: &mut Writer<Vec<u8>>, tag: &str, value: &str) -> Result<()> {
    writer.write_event(Event::Start(BytesStart::new(tag)))?;
    writer.write_event(Event::Text(BytesText::new(value)))?;
    writer.write_event(Event::End(BytesEnd::new(tag)))?;
    Ok(())
}

fn managed_path(path: &Path, root: &Path) -> Result<String> {
    let checked = || -> Result<String> {
        if !path.is_absolute() || !path.symlink_metadata()?.is_file() {
            return Err(Error::new("Expected a regular managed image"));
        }
        let path = path.canonicalize()?;
        if !path.starts_with(root) {
            return Err(Error::new("Image is outside the managed directory"));
        }
        File::open(&path)?;
        let path = path
            .to_str()
            .ok_or_else(|| Error::new("Image path is not UTF-8"))?;
        if path
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}'))
        {
            return Err(Error::new(
                "Image path cannot be represented in the GNOME XML",
            ));
        }
        Ok(path.into())
    };
    checked().map_err(|e| e.context(path.display()))
}

/// Check the subset emitted by Daylight independently of the desktop parser.
pub fn validate(xml: &[u8]) -> Result<()> {
    decode(xml).map(|_| ())
}

fn decode(xml: &[u8]) -> Result<Wallpaper> {
    let mut reader = Reader::from_reader(xml);
    let mut depth = 0usize;
    let mut root_seen = false;
    loop {
        match reader.read_event()? {
            Event::Start(node) => {
                if depth == 0 && (root_seen || node.name().as_ref() != "background") {
                    return Err(Error::new("Expected exactly one GNOME background element"));
                }
                root_seen = true;
                depth += 1;
            }
            Event::End(_) => {
                depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| Error::new("Unexpected closing element"))?;
            }
            Event::DocType(_) | Event::PI(_) => return Err(Error::new("Unexpected XML directive")),
            Event::Eof => break,
            _ => {}
        }
    }
    if depth != 0 || !root_seen {
        return Err(Error::new("Incomplete GNOME background element"));
    }
    let xml = std::str::from_utf8(xml).map_err(|e| Error::new(e.to_string()))?;
    let result: Wallpaper = quick_xml::de::from_str(xml).map_err(|e| Error::new(e.to_string()))?;
    let Anchor {
        year,
        month,
        day,
        hour,
        minute,
        second,
    } = result.starttime;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    if !(1970..=9999).contains(&year)
        || !(1..=days).contains(&day)
        || !(0..24).contains(&hour)
        || !(0..60).contains(&minute)
        || !(0..60).contains(&second)
    {
        return Err(Error::new("Invalid slideshow start date"));
    }
    let segments = &result.segments;
    if segments.len() < 4
        || !matches!(segments.first(), Some(Segment::Static { .. }))
        || segments.iter().any(|segment| segment.duration() == 0)
        || segments
            .iter()
            .map(|segment| u64::from(segment.duration()))
            .sum::<u64>()
            != u64::from(DAY_SECONDS)
    {
        return Err(Error::new(
            "A Daylight slideshow must contain a complete 24-hour cycle",
        ));
    }
    for (i, segment) in segments.iter().enumerate() {
        match segment {
            Segment::Static { file, .. } if !Path::new(file).is_absolute() => {
                return Err(Error::new("Slideshow image paths must be absolute"));
            }
            Segment::Transition {
                style, from, to, ..
            } => {
                let Segment::Static { file: prev, .. } =
                    &segments[(i + segments.len() - 1) % segments.len()]
                else {
                    return Err(Error::new("A transition must follow a static image"));
                };
                let Segment::Static { file: next, .. } = &segments[(i + 1) % segments.len()] else {
                    return Err(Error::new("A transition must lead to a static image"));
                };
                if style != "overlay" || from != prev || to != next {
                    return Err(Error::new(
                        "A transition must connect the adjacent static images",
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(result)
}
