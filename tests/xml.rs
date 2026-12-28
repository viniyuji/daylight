use daylight::{
    domain::{Cycle, DAY_SECONDS},
    gnome::slideshow::{Anchor, render, validate},
};
use std::{fs, path::PathBuf};

const START: Anchor = Anchor {
    year: 2026,
    month: 12,
    day: 28,
    hour: 5,
    minute: 30,
    second: 0,
};

fn cycle(fade: u32) -> Cycle {
    Cycle::new(
        ["05:30", "07:00", "17:30", "19:00"].map(|s| s.parse().unwrap()),
        fade,
    )
    .unwrap()
}

fn assets() -> (tempfile::TempDir, [PathBuf; 4]) {
    let dir = tempfile::tempdir().unwrap();
    let images = ["A & <B> á #%.png", "day.png", "dusk.png", "night.png"].map(|name| {
        let image = dir.path().join(name);
        fs::write(&image, b"XML validation does not decode images").unwrap();
        image
    });
    (dir, images)
}

#[test]
fn round_trips_special_paths_and_fades_back_to_the_first_asset() {
    let (dir, images) = assets();
    let bytes = render(&cycle(120), START, &images, dir.path()).unwrap();
    validate(&bytes).unwrap();
    let xml = String::from_utf8(bytes).unwrap();
    assert!(xml.contains("A &amp; &lt;B&gt; á #%.png"));
    assert!(xml.ends_with("</transition>\n</background>\n"));
    assert!(xml.contains("<to>") && !xml.contains("file://"));
    let last = xml.rsplit_once("<transition").unwrap().1;
    assert!(last.contains("night.png") && last.contains("A &amp; &lt;B&gt; á #%.png"));
    let durations: u32 = xml
        .match_indices("<duration>")
        .map(|(i, _)| {
            xml[i + "<duration>".len()..]
                .split('<')
                .next()
                .unwrap()
                .parse::<u32>()
                .unwrap()
        })
        .sum();
    assert_eq!(durations, DAY_SECONDS);
}

#[test]
fn transition_zero_has_only_static_segments_and_malformed_outputs_are_rejected() {
    let (dir, images) = assets();
    let bytes = render(&cycle(0), START, &images, dir.path()).unwrap();
    let xml = String::from_utf8(bytes).unwrap();
    assert!(xml.matches("<static>").count() > 4);
    assert!(!xml.contains("<transition"));
    assert!(validate("<background/>".as_bytes()).is_err());
    assert!(validate(xml.replacen("<background>", "<wallpapers>", 1).as_bytes()).is_err());
    assert!(validate(xml.replacen("<month>12", "<month>13", 1).as_bytes()).is_err());
    assert!(validate(xml.replacen("<duration>", "<duration>0.", 1).as_bytes()).is_err());
    assert!(validate(format!("<!DOCTYPE background>{xml}").as_bytes()).is_err());
}

#[test]
fn rejects_image_files_outside_the_library_and_missing_files() {
    let (dir, mut images) = assets();
    let other = tempfile::NamedTempFile::new().unwrap();
    images[1] = other.path().to_owned();
    assert!(render(&cycle(0), START, &images, dir.path()).is_err());
    images[1] = dir.path().join("not there.png");
    assert!(render(&cycle(0), START, &images, dir.path()).is_err());
}
