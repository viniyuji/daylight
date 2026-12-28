use adw::prelude::*;
use daylight::{
    Error, Result,
    domain::{Collection, Frame, Library, Phase},
    storage::Store,
};
use std::{path::Path, rc::Rc};

pub(super) enum Command {
    Changed,
    Import(Option<Phase>),
    UseImage(Phase),
    Remove(Phase),
    Swap(Phase, Phase),
    PreviewAt,
    PreviewNow,
}

pub(super) struct Editor {
    pub root: gtk::ScrolledWindow,
    pub preview_time: gtk::Scale,
    name: adw::EntryRow,
    description: adw::EntryRow,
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
            name: object(&b, "name"),
            description: object(&b, "description"),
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
        for field in [self.name.clone(), self.description.clone()] {
            let handler = handler.clone();
            field.connect_changed(move |_| handler(Command::Changed));
        }
        let h = handler.clone();
        self.fade.connect_changed(move |_| h(Command::Changed));
        let h = handler.clone();
        let fade = self.fade.clone();
        self.fade_enabled.connect_active_notify(move |s| {
            fade.set_sensitive(s.is_active());
            h(Command::Changed);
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
            row.time.connect_changed(move |_| h(Command::Changed));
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
        self.fade
            .set_value(f64::from(if collection.fade_seconds == 0 {
                60
            } else {
                collection.fade_seconds
            }));
        self.fade_enabled.set_active(collection.fade_seconds > 0);
        self.fade.set_sensitive(collection.fade_seconds > 0);
        for phase in Phase::ALL {
            self.rows[phase.index()]
                .time
                .set_text(&collection.slot(phase).start.to_string());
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
        collection.fade_seconds = if self.fade_enabled.is_active() {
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
            collection.slot_mut(phase).start = self.rows[phase.index()]
                .time
                .text()
                .parse()
                .map_err(|error: Error| error.context(phase.label()))?;
        }
        collection.cycle()?;
        Ok(collection)
    }

    pub fn show_validation(&self, message: Option<&str>) {
        self.validation.set_visible(message.is_some());
        self.validation.set_label(message.unwrap_or_default());
    }

    pub fn refresh_slots(&self, draft: &Collection, library: &Library, store: &Store) {
        for (i, row) in self.rows.iter().enumerate() {
            let asset = draft.slots[i]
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

    pub fn render_preview(&self, collection: Option<&Collection>, store: &Store) {
        let seconds = self.preview_time.value() as u32;
        let hhmm = format!("{:02}:{:02}", seconds / 3600, seconds / 60 % 60);
        let frame = collection.and_then(|c| c.cycle().ok().map(|plan| plan.frame_at(seconds)));
        let image = |phase| {
            collection
                .and_then(|c| c.slot(phase).asset.as_ref())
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
            handler(match action {
                Command::Import(phase) => Command::Import(phase),
                Command::UseImage(phase) => Command::UseImage(phase),
                Command::Remove(phase) => Command::Remove(phase),
                Command::Swap(a, b) => Command::Swap(a, b),
                _ => unreachable!("only slot actions are used in a row"),
            });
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
