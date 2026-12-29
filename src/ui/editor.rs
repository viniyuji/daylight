use adw::prelude::*;
use daylight::{
    Error, Result,
    domain::{Collection, CollectionKind, Frame, ImageSchedule, Library, Media, Phase},
    storage::Store,
};
use std::{path::Path, rc::Rc};

use super::live_video::LiveVideo;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Changed(Option<CollectionKind>),
    ChooseVideo,
    RemoveVideo,
    EnableExtension,
    Import(Option<Phase>),
    UseImage(Phase),
    Remove(Phase),
    Swap(Phase, Phase),
    PreviewAt,
    PreviewNow,
}

impl Command {
    pub fn applies_to(self, kind: CollectionKind) -> bool {
        let required = match self {
            Self::Changed(required) => required,
            Self::ChooseVideo | Self::RemoveVideo | Self::EnableExtension => {
                Some(CollectionKind::Video)
            }
            Self::Import(_)
            | Self::UseImage(_)
            | Self::Remove(_)
            | Self::Swap(_, _)
            | Self::PreviewAt
            | Self::PreviewNow => Some(CollectionKind::Images),
        };
        required.is_none_or(|required| required == kind)
    }
}

pub(super) struct Editor {
    pub root: gtk::ScrolledWindow,
    pub preview_time: gtk::Scale,
    pub live_video: LiveVideo,
    name: adw::EntryRow,
    description: adw::EntryRow,
    image_groups: [gtk::Widget; 3],
    video_group: adw::PreferencesGroup,
    fade_enabled: gtk::Switch,
    fade: gtk::SpinButton,
    preview_label: gtk::Label,
    preview_empty: gtk::Label,
    from: gtk::Picture,
    to: gtk::Picture,
    validation: gtk::Label,
    import: gtk::Button,
    now: gtk::Button,
    rows: [SlotRow; 4],
}

struct SlotRow {
    row: adw::ActionRow,
    picture: gtk::Picture,
    time: gtk::Entry,
    popover: gtk::Popover,
    actions: gtk::Box,
}

impl Editor {
    pub fn new() -> Self {
        let b = gtk::Builder::from_resource("/io/github/viniyuji/Daylight/ui/collection-editor.ui");
        let group: adw::PreferencesGroup = object(&b, "schedule");
        let rows = Phase::ALL.map(|phase| {
            let row = SlotRow::new(phase);
            group.add(&row.row);
            row
        });
        Self {
            root: object(&b, "editor"),
            preview_time: object(&b, "preview_time"),
            live_video: LiveVideo::new(&b),
            name: object(&b, "name"),
            description: object(&b, "description"),
            image_groups: ["image_preview", "schedule", "transitions"].map(|id| object(&b, id)),
            video_group: object(&b, "live_video"),
            fade_enabled: object(&b, "fade_enabled"),
            fade: object(&b, "fade"),
            preview_label: object(&b, "preview_label"),
            preview_empty: object(&b, "preview_empty"),
            from: object(&b, "preview_from"),
            to: object(&b, "preview_to"),
            validation: object(&b, "validation"),
            import: object(&b, "import"),
            now: object(&b, "preview_now"),
            rows,
        }
    }

    pub fn connect(&self, handler: impl Fn(Command) + 'static) {
        let handler = Rc::new(handler);
        self.live_video.connect(handler.clone());
        for field in [self.name.clone(), self.description.clone()] {
            let handler = handler.clone();
            field.connect_changed(move |_| handler(Command::Changed(None)));
        }
        let schedule_changed = Command::Changed(Some(CollectionKind::Images));
        let h = handler.clone();
        self.fade.connect_changed(move |_| h(schedule_changed));
        let h = handler.clone();
        let fade = self.fade.clone();
        self.fade_enabled.connect_active_notify(move |s| {
            fade.set_sensitive(s.is_active());
            h(schedule_changed);
        });
        let h = handler.clone();
        self.import
            .connect_clicked(move |_| h(Command::Import(None)));
        let h = handler.clone();
        self.now.connect_clicked(move |_| h(Command::PreviewNow));
        let h = handler.clone();
        self.preview_time
            .connect_value_changed(move |_| h(Command::PreviewAt));
        for phase in Phase::ALL {
            let row = &self.rows[phase.index()];
            let h = handler.clone();
            row.time.connect_changed(move |_| h(schedule_changed));
            for (label, action) in [
                ("Import Image…", Command::Import(Some(phase))),
                ("Use Imported Image…", Command::UseImage(phase)),
                ("Remove Image", Command::Remove(phase)),
            ] {
                row.action(label, action, handler.clone());
            }
            row.actions
                .append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            for other in Phase::ALL.into_iter().filter(|other| other != &phase) {
                row.action(
                    &format!("Swap with {}", other.label()),
                    Command::Swap(phase, other),
                    handler.clone(),
                );
            }
        }
    }

    pub fn load(&self, collection: &Collection) {
        self.name.set_text(&collection.name);
        self.description.set_text(&collection.description);
        let images = collection.kind() == CollectionKind::Images;
        for group in &self.image_groups {
            group.set_visible(images);
        }
        self.video_group.set_visible(!images);
        match &collection.media {
            Media::Video(video) => self
                .live_video
                .play_in_power_saver
                .set_active(video.play_in_power_saver),
            Media::Images(schedule) => {
                let fading = schedule.fade_seconds > 0;
                self.fade
                    .set_value(f64::from(if fading { schedule.fade_seconds } else { 60 }));
                self.fade_enabled.set_active(fading);
                self.fade.set_sensitive(fading);
                for phase in Phase::ALL {
                    self.rows[phase.index()]
                        .time
                        .set_text(&schedule.slot(phase).start.to_string());
                }
            }
        }
    }

    pub fn read(&self, draft: &Collection) -> Result<Collection> {
        let mut collection = draft.clone();
        collection.name = self.name.text().trim().to_owned();
        collection.description = self.description.text().to_string();
        if collection.name.is_empty()
            || collection.name.len() > 512
            || collection.description.len() > 8192
        {
            return Err(Error::new(
                "Enter a name and keep the name and description within their limits",
            ));
        }
        match &mut collection.media {
            Media::Video(video) => {
                video.play_in_power_saver = self.live_video.play_in_power_saver.is_active()
            }
            Media::Images(schedule) => self.read_schedule(schedule)?,
        }
        Ok(collection)
    }

    fn read_schedule(&self, schedule: &mut ImageSchedule) -> Result<()> {
        schedule.fade_seconds = if self.fade_enabled.is_active() {
            self.fade
                .text()
                .parse::<u32>()
                .ok()
                .filter(|seconds| *seconds > 0)
                .ok_or_else(|| Error::new("Enter a positive fade duration in seconds"))?
        } else {
            0
        };
        for phase in Phase::ALL {
            schedule.slot_mut(phase).start = self.rows[phase.index()]
                .time
                .text()
                .parse()
                .map_err(|error: Error| error.context(phase.label()))?;
        }
        schedule.cycle()?;
        Ok(())
    }

    pub fn refresh(&self, draft: &Collection, library: &Library, store: &Store) {
        let parsed = self.read(draft);
        let message = parsed.as_ref().err().map(ToString::to_string);
        self.validation.set_visible(message.is_some());
        self.validation
            .set_label(message.as_deref().unwrap_or_default());
        if let Media::Images(schedule) = &draft.media {
            self.refresh_slots(schedule, library, store);
            self.render_preview(
                match &parsed {
                    Ok(Collection {
                        media: Media::Images(schedule),
                        ..
                    }) => Some(schedule),
                    _ => None,
                },
                store,
            );
        }
    }

    fn refresh_slots(&self, schedule: &ImageSchedule, library: &Library, store: &Store) {
        for (i, row) in self.rows.iter().enumerate() {
            let asset = schedule.slots[i]
                .asset
                .as_ref()
                .and_then(|id| library.assets.get(id));
            let subtitle = asset.map(|a| format!("{} · {} × {}", a.name, a.width, a.height));
            row.row
                .set_subtitle(subtitle.as_deref().unwrap_or("No image"));
            let path = asset
                .map(|asset| store.thumbnail_path(&asset.id))
                .filter(|path| path.is_file());
            set_picture(&row.picture, path.as_deref());
        }
    }

    fn render_preview(&self, schedule: Option<&ImageSchedule>, store: &Store) {
        let seconds = self.preview_time.value() as u32;
        let hhmm = format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60);
        let frame = schedule.and_then(|s| s.cycle().ok().map(|plan| plan.frame_at(seconds)));
        let image = |phase| {
            schedule
                .and_then(|s| s.slot(phase).asset.as_ref())
                .map(|id| store.thumbnail_path(id))
                .filter(|p| p.is_file())
        };
        let (label, from, to, opacity) = match frame {
            Some(Frame::Still(phase)) => (
                format!("{hhmm} · {}", phase.label()),
                image(phase),
                None,
                0.0,
            ),
            Some(Frame::Fade {
                from,
                to,
                elapsed,
                duration,
            }) => (
                format!("{hhmm} · {} → {}", from.label(), to.label()),
                image(from),
                image(to),
                f64::from(elapsed) / f64::from(duration),
            ),
            None => (format!("{hhmm} · Preview unavailable"), None, None, 0.0),
        };
        self.preview_label.set_label(&label);
        self.preview_empty.set_label(if frame.is_some() {
            "Choose an image for this period"
        } else {
            "Enter a valid daily schedule to preview it"
        });
        self.preview_empty
            .set_visible(from.is_none() && to.is_none());
        set_picture(&self.from, from.as_deref());
        set_picture(&self.to, to.as_deref());
        self.to.set_opacity(opacity);
    }
}

impl SlotRow {
    fn new(phase: Phase) -> Self {
        let row = adw::ActionRow::builder()
            .title(phase.label())
            .use_markup(false)
            .subtitle_lines(1)
            .build();
        let picture = gtk::Picture::builder()
            .content_fit(gtk::ContentFit::Cover)
            .can_shrink(true)
            .width_request(46)
            .height_request(34)
            .valign(gtk::Align::Center)
            .overflow(gtk::Overflow::Hidden)
            .build();
        picture.add_css_class("daylight-thumb");
        row.add_prefix(&picture);
        let time = gtk::Entry::builder()
            .valign(gtk::Align::Center)
            .width_chars(5)
            .max_width_chars(5)
            .max_length(5)
            .placeholder_text("HH:MM")
            .build();
        time.add_css_class("daylight-captions");
        time.update_property(&[gtk::accessible::Property::Label(&format!(
            "{} start time",
            phase.label()
        ))]);
        row.add_suffix(&time);
        let actions = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let popover = gtk::Popover::builder().child(&actions).build();
        let menu = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(format!("{} image actions", phase.label()))
            .valign(gtk::Align::Center)
            .popover(&popover)
            .build();
        row.add_suffix(&menu);
        Self {
            row,
            picture,
            time,
            popover,
            actions,
        }
    }

    fn action(&self, label: &str, action: Command, handler: Rc<impl Fn(Command) + 'static>) {
        let button = gtk::Button::with_label(label);
        button.add_css_class("flat");
        // Use a weak reference; this button is a child of the popover.
        let popover = self.popover.downgrade();
        button.connect_clicked(move |_| {
            if let Some(popover) = popover.upgrade() {
                popover.popdown();
            }
            handler(action);
        });
        self.actions.append(&button);
    }
}

pub(super) fn object<T: IsA<glib::Object>>(builder: &gtk::Builder, id: &str) -> T {
    builder
        .object(id)
        .unwrap_or_else(|| panic!("missing UI resource object: {id}"))
}

fn set_picture(picture: &gtk::Picture, path: Option<&Path>) {
    let before = picture.file().and_then(|file| file.path());
    if before.as_deref() != path {
        picture.set_filename(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daylight::domain::VideoSource;
    use std::cell::Cell;

    fn video(collection: &Collection) -> &VideoSource {
        let Media::Video(video) = &collection.media else {
            panic!("expected a video collection")
        };
        video
    }

    #[test]
    #[ignore = "requires a GTK display"]
    fn power_policy_round_trips_without_resetting_on_status_refresh() {
        adw::init().unwrap();
        gio::resources_register_include!("daylight.gresource").unwrap();
        let editor = Editor::new();
        let images = Collection::new("0".repeat(32).try_into().unwrap());
        let mut collection = Collection::new_with_kind(images.id.clone(), CollectionKind::Video);
        let Media::Video(source) = &mut collection.media else {
            unreachable!()
        };
        source.live_video = Some("/example/clip.webm".into());

        editor.load(&images);
        editor.rows[0].time.set_text("bad");
        assert!(editor.read(&images).is_err());
        editor.load(&collection);
        editor
            .live_video
            .show_source(video(&collection).live_video.as_deref());
        assert_eq!(editor.read(&collection).unwrap(), collection); // Ignores the hidden invalid time.
        let switch = &editor.live_video.play_in_power_saver;
        assert!(switch.is_visible() && switch.is_active());

        let changed = Rc::new(Cell::new(false));
        let observed = changed.clone();
        editor.connect(move |cmd| {
            if matches!(cmd, Command::Changed(Some(CollectionKind::Video))) {
                observed.set(true);
            }
        });
        switch.set_active(false);
        assert!(changed.get());
        editor.name.set_text("Unsaved name");
        editor
            .live_video
            .show_source(video(&collection).live_video.as_deref());
        let edited = editor.read(&collection).unwrap();
        assert!(!video(&edited).play_in_power_saver && video(&collection).play_in_power_saver);
        assert_eq!(edited.name, "Unsaved name");
        assert_eq!(video(&edited).live_video, video(&collection).live_video);

        editor.load(&collection);
        assert!(switch.is_active());
        let mut without_video = edited;
        let Media::Video(source) = &mut without_video.media else {
            unreachable!()
        };
        source.live_video = None;
        editor.load(&without_video);
        editor.live_video.show_source(None);
        assert!(switch.is_visible() && !switch.is_active());
        assert_eq!(editor.read(&without_video).unwrap(), without_video);
        assert!(!without_video.is_complete());

        editor.load(&images);
        assert!(!switch.is_visible());
        switch.set_active(true);
        assert_eq!(editor.read(&images).unwrap(), images); // Ignores the hidden preference.
    }
}
