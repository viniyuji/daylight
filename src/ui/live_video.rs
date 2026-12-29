use adw::prelude::*;
use daylight::{Error, Result, domain::CollectionKind, gnome::live::ExtensionStatus};
use std::{
    cell::OnceCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use super::editor::{Command, object};
pub(super) use daylight::gnome::poster::check_source;

pub(super) struct LiveVideo {
    pub play_in_power_saver: gtk::Switch,
    power_row: adw::ActionRow,
    power_status: OnceCell<gtk::ExpressionWatch>,
    source: adw::ActionRow,
    extension: adw::ActionRow,
    file_problem: gtk::Label,
    choose: gtk::Button,
    remove: gtk::Button,
    enable: gtk::Button,
}

impl LiveVideo {
    pub fn new(builder: &gtk::Builder) -> Self {
        Self {
            play_in_power_saver: object(builder, "play_in_power_saver"),
            power_row: object(builder, "power_saver_row"),
            power_status: OnceCell::new(),
            source: object(builder, "video_source"),
            extension: object(builder, "video_extension"),
            file_problem: object(builder, "video_file_problem"),
            choose: object(builder, "choose_video"),
            remove: object(builder, "remove_video"),
            enable: object(builder, "enable_extension"),
        }
    }

    pub fn connect(&self, handler: Rc<impl Fn(Command) + 'static>) {
        let h = handler.clone();
        self.choose
            .connect_clicked(move |_| h(Command::ChooseVideo));
        let h = handler.clone();
        self.remove
            .connect_clicked(move |_| h(Command::RemoveVideo));
        let h = handler.clone();
        self.play_in_power_saver
            .connect_active_notify(move |_| h(Command::Changed(Some(CollectionKind::Video))));
        self.enable
            .connect_clicked(move |_| handler(Command::EnableExtension));
    }

    pub fn show_source(&self, path: Option<&Path>) {
        let name = path
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy());
        self.source.set_title(match path {
            Some(_) => name.as_deref().unwrap_or("Video file"),
            None => "No video selected",
        });
        let path = path.map(|path| path.to_string_lossy());
        self.source
            .set_subtitle(path.as_deref().unwrap_or_default());
        self.source.set_tooltip_text(path.as_deref());
        self.remove.set_visible(path.is_some());
        self.power_status.get_or_init(|| self.watch_power_status());
        self.extension.set_subtitle("Checking availability…");
        self.enable.set_visible(false);
        self.file_problem.set_visible(false);
    }

    // Both inputs are observable properties. Profile changes update only the explanation,
    // never the draft, and image-only collections don't start a power monitor.
    fn watch_power_status(&self) -> gtk::ExpressionWatch {
        let ordinary = self.power_row.subtitle().unwrap_or_default();
        gtk::ClosureExpression::new::<String>(
            [
                gio::PowerProfileMonitor::get_default().property_expression("power-saver-enabled"),
                self.play_in_power_saver.property_expression_weak("active"),
            ],
            glib::closure_local!(move |_: Option<glib::Object>, saving: bool, play: bool| -> String {
                if saving && !play {
                    "Power Saver is on. With this setting, video pauses in this profile. Video always pauses when the screen locks or the computer suspends.".into()
                } else {
                    ordinary.to_string()
                }
            }),
        )
        .bind(&self.power_row, "subtitle", None::<&glib::Object>)
    }

    pub fn show_status(&self, file: Result<()>, extension: Result<ExtensionStatus>) {
        self.file_problem.set_visible(file.is_err());
        if let Err(error) = file {
            self.file_problem
                .set_label(&format!("Video file unavailable: {error}"));
        }
        self.enable
            .set_visible(matches!(extension, Ok(ExtensionStatus::Disabled)));
        match extension {
            Ok(ExtensionStatus::Enabled) => self.extension.set_subtitle("Enabled"),
            Ok(ExtensionStatus::Disabled) => self.extension.set_subtitle("Disabled. Enable Daylight Live for video playback."),
            Ok(ExtensionStatus::Outdated) => self.extension.set_subtitle("GNOME is using an older Daylight Live. After updating the extension, log out and back in to load it."),
            Ok(ExtensionStatus::Unavailable) => self.extension.set_subtitle("Not available in this session. Video playback needs Daylight Live on GNOME 50 Wayland. If you just installed it, log out and back in."),
            Err(error) => self
                .extension
                .set_subtitle(&format!("Could not check the extension: {error}")),
        }
    }
}

pub(super) fn chooser() -> gtk::FileDialog {
    let videos = gtk::FileFilter::new();
    videos.set_name(Some("Video files"));
    videos.add_mime_type("video/*");
    // Not all playable containers are identified as video by the desktop's MIME database.
    let all = gtk::FileFilter::new();
    all.set_name(Some("All files"));
    all.add_pattern("*");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&videos);
    filters.append(&all);
    gtk::FileDialog::builder()
        .title("Choose Live Video")
        .modal(true)
        .filters(&filters)
        .default_filter(&videos)
        .build()
}

pub(super) fn local_path(file: &gio::File) -> Result<PathBuf> {
    file.path()
        .filter(|_| file.is_native())
        .ok_or_else(|| Error::new("Choose a local video file, not a remote location."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn checks_the_local_reference_without_changing_it() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("original video.webm");
        let link = dir.path().join("linked video.webm");
        fs::write(&target, b"source bytes").unwrap();
        symlink(&target, &link).unwrap();
        let path = local_path(&gio::File::for_path(&link)).unwrap();
        assert_eq!(path, link);
        check_source(&path).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"source bytes");
        fs::remove_file(&target).unwrap();
        assert!(check_source(&path).is_err());
    }

    #[test]
    fn rejects_nonlocal_empty_and_nonregular_sources() {
        let dir = tempfile::tempdir().unwrap();
        assert!(local_path(&gio::File::for_uri("https://example.test/clip.mp4")).is_err());
        assert!(check_source(Path::new("relative.mp4")).is_err());
        assert!(check_source(dir.path()).is_err());
        let empty = tempfile::NamedTempFile::new_in(&dir).unwrap();
        assert!(check_source(empty.path()).is_err());
        let still = dir.path().join("not-a-video.mp4");
        fs::write(&still, b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(
            check_source(&still)
                .unwrap_err()
                .to_string()
                .contains("still image")
        );
    }
}
