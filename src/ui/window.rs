use adw::prelude::*;
use daylight::{
    APP_ID, Error, Result,
    application::{
        collections,
        wallpaper::{self, Status},
    },
    domain::{Collection, CollectionKind, Id, ImageSchedule, Library, Media, Phase},
    gnome::{
        clock::{LocalClock, seconds_now},
        live,
        settings::{self, GnomeDesktop},
    },
    images::{import_image, rebuild_thumbnail},
    storage::Store,
};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use super::{
    editor::{Command, Editor, object},
    live_video,
};

const ROOT: &str = "/io/github/viniyuji/Daylight/ui/window.ui";

pub fn open(app: &adw::Application) {
    let b = gtk::Builder::from_resource(ROOT);
    let window: adw::ApplicationWindow = object(&b, "window");
    window.set_application(Some(app));
    window.set_icon_name(Some(APP_ID));
    let store = match Store::from_xdg() {
        Ok(store) => store,
        Err(error) => {
            window.set_content(Some(
                &adw::StatusPage::builder()
                    .icon_name("dialog-error-symbolic")
                    .title("Could not open Daylight")
                    .description(error.to_string())
                    .build(),
            ));
            window.present();
            return;
        }
    };

    let editor = Editor::new();
    let pages: gtk::Stack = object(&b, "pages");
    pages.add_named(&editor.root, Some("editor"));
    let ui = Rc::new(Window {
        window,
        store,
        pages,
        editor,
        split: object(&b, "split"),
        content_page: object(&b, "content_page"),
        list: object(&b, "collections"),
        save: object(&b, "save"),
        apply: object(&b, "apply"),
        toasts: object(&b, "toasts"),
        banner: object(&b, "banner"),
        operation: object(&b, "operation"),
        operation_label: object(&b, "operation_label"),
        spinner: object(&b, "spinner"),
        cancel_button: object(&b, "cancel_import"),
        model: RefCell::new(Model::default()),
        loading: Cell::new(false),
        busy: Cell::new(false),
        populated: Cell::new(false),
        selecting: Cell::new(false),
        checking: Cell::new(false),
        check_again: Cell::new(false),
        checking_video: Cell::new(false),
        check_video_again: Cell::new(false),
        now: Cell::new(true),
        setting_preview: Cell::new(false),
        cancelled: RefCell::new(None),
        attempted_thumbnails: RefCell::new(BTreeSet::new()),
        watcher: RefCell::new(None),
    });
    ui.connect(&b);
    ui.repaint_actions();
    ui.window.present();
    ui.reload();
}

#[derive(Default)]
struct Model {
    library: Library,
    draft: Option<Collection>,
    status: Option<Status>,
    status_error: Option<String>,
    unreadable_video: Option<PathBuf>,
}

impl Model {
    fn source_unavailable(&self, draft: &Collection) -> bool {
        let Some(unreadable) = &self.unreadable_video else {
            return false;
        };
        matches!(&draft.media, Media::Video(video) if video.live_video.as_ref() == Some(unreadable))
    }
}

struct Window {
    window: adw::ApplicationWindow,
    store: Store,
    pages: gtk::Stack,
    editor: Editor,
    split: adw::NavigationSplitView,
    content_page: adw::NavigationPage,
    list: gtk::ListBox,
    save: gtk::Button,
    apply: gtk::Button,
    toasts: adw::ToastOverlay,
    banner: adw::Banner,
    operation: gtk::Box,
    operation_label: gtk::Label,
    spinner: gtk::Spinner,
    cancel_button: gtk::Button,
    model: RefCell<Model>,
    loading: Cell<bool>,
    busy: Cell<bool>,
    populated: Cell<bool>,
    selecting: Cell<bool>,
    checking: Cell<bool>,
    check_again: Cell<bool>,
    checking_video: Cell<bool>,
    check_video_again: Cell<bool>,
    now: Cell<bool>,
    setting_preview: Cell<bool>,
    cancelled: RefCell<Option<Arc<AtomicBool>>>,
    attempted_thumbnails: RefCell<BTreeSet<Id>>,
    watcher: RefCell<Option<gio::Settings>>,
}

impl Window {
    fn connect(self: &Rc<Self>, b: &gtk::Builder) {
        // The controller lives exactly as long as its window. All other GTK signals use Weak.
        let keep_alive = RefCell::new(Some(self.clone()));
        self.window.connect_destroy(move |_| {
            keep_alive.take();
        });

        let menu = gio::Menu::new();
        for (name, label, action) in [
            (
                "restore",
                "Restore Previous Wallpaper",
                Self::restore as fn(&Rc<Self>),
            ),
            ("duplicate", "Duplicate Collection", Self::duplicate),
            ("delete", "Delete Collection…", Self::delete),
            ("reload", "Reload Library", Self::reload_requested),
        ] {
            self.action(name, action);
            menu.append(Some(label), Some(&format!("win.{name}")));
        }
        object::<gtk::MenuButton>(b, "menu").set_menu_model(Some(&menu));
        self.action("save", Self::save);
        self.action("new", Self::new_collection);
        self.save.set_action_name(Some("win.save"));
        object::<gtk::Button>(b, "empty_new").set_action_name(Some("win.new"));
        object::<gtk::Button>(b, "new_collection").set_action_name(Some("win.new"));
        let weak = Rc::downgrade(self);
        self.apply.connect_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.apply();
            }
        });
        let weak = Rc::downgrade(self);
        self.cancel_button.connect_clicked(move |button| {
            if let Some(ui) = weak.upgrade()
                && let Some(cancelled) = ui.cancelled.borrow().as_ref()
            {
                cancelled.store(true, Ordering::Relaxed);
                button.set_sensitive(false);
                ui.operation_label.set_label("Cancelling import…");
            }
        });
        let weak = Rc::downgrade(self);
        self.editor.connect(move |command| {
            if let Some(ui) = weak.upgrade() {
                ui.editor_command(command);
            }
        });
        let weak = Rc::downgrade(self);
        self.list.connect_row_selected(move |_, row| {
            if let Some(ui) = weak.upgrade()
                && !ui.selecting.get()
                && !ui.busy.get()
                && let Some(row) = row
            {
                let id = ui
                    .model
                    .borrow()
                    .library
                    .collections
                    .get(row.index() as usize)
                    .map(|c| c.id.clone());
                if let Some(id) = id {
                    ui.select(id);
                }
            }
        });
        let weak = Rc::downgrade(self);
        self.list.connect_row_activated(move |_, row| {
            if let Some(ui) = weak.upgrade()
                && !ui.busy.get()
                && ui.list.selected_row().as_ref() == Some(row)
            {
                ui.split.set_show_content(true);
            }
        });
        let weak = Rc::downgrade(self);
        self.banner.connect_button_clicked(move |_| {
            if let Some(ui) = weak.upgrade() {
                ui.realign();
            }
        });
        let weak = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            let Some(ui) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if ui.busy.get() {
                ui.toast("Wait for the current operation to finish");
                return glib::Propagation::Stop;
            }
            if !ui.dirty() {
                return glib::Propagation::Proceed;
            }
            ui.discard(move |ui| {
                ui.model.borrow_mut().draft = None;
                ui.window.close();
            });
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |window| {
            if window.is_active()
                && let Some(ui) = weak.upgrade()
            {
                ui.check_wallpaper();
                ui.check_live_video();
            }
        });
        let weak = Rc::downgrade(self);
        *self.watcher.borrow_mut() = settings::watch(move || {
            if let Some(ui) = weak.upgrade() {
                ui.check_wallpaper();
            }
        })
        .ok();
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local(15, move || {
            if let Some(ui) = weak.upgrade() {
                ui.update_preview_time();
                ui.check_wallpaper();
                glib::ControlFlow::Continue
            } else {
                glib::ControlFlow::Break
            }
        });
    }

    fn action(self: &Rc<Self>, name: &str, action: fn(&Rc<Self>)) {
        let simple = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(self);
        simple.connect_activate(move |_, _| {
            if let Some(ui) = weak.upgrade() {
                action(&ui);
            }
        });
        self.window.add_action(&simple);
    }

    fn enable_action(&self, name: &str, enabled: bool) {
        if let Some(action) = self
            .window
            .lookup_action(name)
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(enabled);
        }
    }

    fn run<T: Send + 'static>(
        self: &Rc<Self>,
        label: &str,
        task: impl FnOnce(Store) -> Result<T> + Send + 'static,
        done: impl FnOnce(&Rc<Self>, Result<T>) + 'static,
    ) {
        if self.busy.replace(true) {
            return;
        }
        self.operation.set_visible(true);
        self.operation_label.set_label(label);
        self.cancel_button
            .set_visible(self.cancelled.borrow().is_some());
        self.cancel_button.set_sensitive(true);
        self.spinner.start();
        self.repaint_actions();
        let store = self.store.clone();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let result = gio::spawn_blocking(move || task(store))
                .await
                .unwrap_or_else(|_| Err(Error::new("A Daylight worker failed")));
            if let Some(ui) = weak.upgrade() {
                ui.busy.set(false);
                ui.cancelled.borrow_mut().take();
                ui.spinner.stop();
                ui.operation.set_visible(false);
                done(&ui, result);
                ui.repaint_actions();
                ui.check_wallpaper();
            }
        });
    }

    fn check_wallpaper(self: &Rc<Self>) {
        if self.busy.get() || self.checking.replace(true) {
            self.check_again.set(true);
            return;
        }
        let store = self.store.clone();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let status = gio::spawn_blocking(move || match GnomeDesktop::connect() {
                Ok(backend) => wallpaper::status(&store, &backend, &LocalClock),
                Err(error) => wallpaper::status_unavailable(&store, error.to_string()),
            })
            .await
            .unwrap_or_else(|_| Err(Error::new("Could not check the GNOME wallpaper")));
            if let Some(ui) = weak.upgrade() {
                ui.checking.set(false);
                if !ui.busy.get() {
                    let mut model = ui.model.borrow_mut();
                    match status {
                        Ok(status) => {
                            model.status = Some(status);
                            model.status_error = None;
                        }
                        Err(error) => {
                            model.status = None;
                            model.status_error = Some(error.to_string());
                        }
                    }
                    drop(model);
                    ui.update_collection_status();
                    ui.repaint_actions();
                }
                if ui.check_again.replace(false) {
                    ui.check_wallpaper();
                }
            }
        });
    }

    fn reload_requested(self: &Rc<Self>) {
        self.discard(Self::reload);
    }

    fn reload(self: &Rc<Self>) {
        let select = self.selected();
        self.attempted_thumbnails.borrow_mut().clear();
        self.run(
            "Opening library…",
            |store| store.library(),
            move |ui, result| match result {
                Ok(library) => ui.show_library(library, select),
                Err(error) => ui.error("Could not open the library", error),
            },
        );
    }

    fn show_library(self: &Rc<Self>, library: Library, select: Option<Id>) {
        let selected = select
            .filter(|id| library.collection(id).is_ok())
            .or_else(|| library.collections.first().map(|c| c.id.clone()));
        self.model.borrow_mut().library = library;
        self.populated.set(true);
        self.repaint_list();
        self.show(selected);
    }

    fn show(self: &Rc<Self>, id: Option<Id>) {
        let draft = id.and_then(|id| self.model.borrow().library.collection(&id).ok().cloned());
        self.model.borrow_mut().draft = draft.clone();
        self.loading.set(true);
        if let Some(draft) = draft {
            self.content_page.set_title(kind_label(draft.kind()));
            self.editor.load(&draft);
            self.pages.set_visible_child_name("editor");
            self.now.set(true);
            self.update_preview_time();
        } else {
            self.content_page.set_title("Collection");
            self.pages.set_visible_child_name("empty");
        }
        self.loading.set(false);
        self.sync_list_selection();
        self.repaint_editor();
        self.check_live_video();
        self.rebuild_thumbnails();
        self.repaint_actions();
    }

    fn selected(&self) -> Option<Id> {
        self.model
            .borrow()
            .draft
            .as_ref()
            .map(|draft| draft.id.clone())
    }

    fn selected_kind(&self) -> Option<CollectionKind> {
        self.model.borrow().draft.as_ref().map(Collection::kind)
    }

    fn select(self: &Rc<Self>, id: Id) {
        if self.selected().as_ref() == Some(&id) {
            return;
        }
        if self.dirty() {
            self.sync_list_selection();
        }
        self.discard(move |ui| {
            ui.show(Some(id));
            ui.split.set_show_content(true);
        });
    }

    fn repaint_list(&self) {
        self.selecting.set(true);
        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        let model = self.model.borrow();
        for collection in &model.library.collections {
            let row = adw::ActionRow::builder()
                .title(&collection.name)
                .use_markup(false)
                .title_lines(1)
                .activatable(true)
                .build();
            row.set_subtitle(collection_status(collection, model.status.as_ref()));
            self.list.append(&row);
        }
        self.selecting.set(false);
    }

    fn sync_list_selection(&self) {
        // GTK still uses the selected row after emitting row-selected, including
        // for accessibility actions. Browsing must not destroy or replace it.
        let model = self.model.borrow();
        let row = model.draft.as_ref().and_then(|draft| {
            let index = model
                .library
                .collections
                .iter()
                .position(|c| c.id == draft.id)?;
            self.list.row_at_index(index as i32)
        });
        if self.list.selected_row() != row {
            self.selecting.set(true);
            self.list.select_row(row.as_ref());
            self.selecting.set(false);
        }
    }

    fn update_collection_status(&self) {
        let model = self.model.borrow();
        for (index, collection) in model.library.collections.iter().enumerate() {
            if let Some(row) = self
                .list
                .row_at_index(index as i32)
                .and_downcast::<adw::ActionRow>()
            {
                row.set_subtitle(collection_status(collection, model.status.as_ref()));
            }
        }
    }

    fn dirty(&self) -> bool {
        let model = self.model.borrow();
        model.draft.as_ref().is_some_and(|draft| {
            self.editor.read(draft).ok().as_ref() != model.library.collection(&draft.id).ok()
        })
    }

    fn repaint_actions(&self) {
        let model = self.model.borrow();
        let busy = self.busy.get();
        let selected = model.draft.is_some();
        let valid = model.draft.as_ref().map(|draft| self.editor.read(draft));
        let dirty = model.draft.as_ref().is_some_and(|draft| {
            valid.as_ref().and_then(|v| v.as_ref().ok()) != model.library.collection(&draft.id).ok()
        });
        let complete = valid
            .as_ref()
            .and_then(|v| v.as_ref().ok())
            .is_some_and(Collection::is_complete);
        let source_unavailable = model
            .draft
            .as_ref()
            .is_some_and(|draft| model.source_unavailable(draft));
        let can_apply = model
            .status
            .as_ref()
            .is_some_and(|status| status.unavailable.is_none());
        self.apply
            .set_sensitive(!busy && !dirty && complete && !source_unavailable && can_apply);
        let hint = match model.draft.as_ref().map(Collection::kind) {
            None => "Create a collection to apply it",
            _ if valid.as_ref().is_some_and(Result::is_err) => {
                "Correct the collection details before applying"
            }
            Some(CollectionKind::Images) if !complete => {
                "Choose an image for every period before applying"
            }
            Some(CollectionKind::Video) if !complete => "Choose a video before applying",
            Some(CollectionKind::Video) if source_unavailable => {
                "Choose a readable video before applying"
            }
            _ if dirty => "Save changes before applying",
            _ if !can_apply => "GNOME wallpaper settings are not available",
            Some(CollectionKind::Images) => "Apply this image schedule to all monitors",
            Some(CollectionKind::Video) => {
                "Apply this video to all monitors. Playback requires the Daylight Live extension."
            }
        };
        self.apply.set_tooltip_text(Some(hint));
        self.enable_action("new", !busy && self.populated.get());
        self.enable_action(
            "save",
            !busy && dirty && valid.as_ref().is_some_and(Result::is_ok),
        );
        self.enable_action("reload", !busy);
        self.enable_action("duplicate", !busy && selected && !dirty);
        self.enable_action("delete", !busy && selected);
        self.enable_action(
            "restore",
            !busy && model.status.as_ref().is_some_and(|s| s.restorable),
        );
        self.editor.root.set_sensitive(!busy);
        self.list.set_sensitive(!busy);

        let (message, button) = if let Some(error) = &model.status_error {
            (Some(error.as_str()), None)
        } else if let Some(status) = &model.status {
            if let Some(error) = &status.unavailable {
                (Some(error.as_str()), None)
            } else if status.interrupted {
                (
                    Some(
                        "A wallpaper update was interrupted. Check the current wallpaper before applying or restoring.",
                    ),
                    None,
                )
            } else if status.external_change {
                (Some("Wallpaper changed outside Daylight"), None)
            } else if status.hidden {
                (Some("GNOME is set to hide the wallpaper"), None)
            } else if status.needs_realign {
                (
                    Some("The local offset changed. Realign the applied wallpaper schedule."),
                    (!busy).then_some("Realign Schedule"),
                )
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        self.banner.set_title(message.unwrap_or_default());
        self.banner.set_button_label(button);
        self.banner.set_revealed(message.is_some());
    }

    fn repaint_editor(&self) {
        let model = self.model.borrow();
        if let Some(draft) = &model.draft {
            self.editor.refresh(draft, &model.library, &self.store);
        }
    }

    fn update_preview_time(&self) {
        if self.now.get()
            && self.selected_kind() == Some(CollectionKind::Images)
            && let Ok(seconds) = seconds_now()
        {
            self.setting_preview.set(true);
            self.editor.preview_time.set_value(f64::from(seconds));
            self.setting_preview.set(false);
        }
    }

    fn rebuild_thumbnails(self: &Rc<Self>) {
        let model = self.model.borrow();
        let Some(Collection {
            media: Media::Images(schedule),
            ..
        }) = &model.draft
        else {
            return;
        };
        let mut attempted = self.attempted_thumbnails.borrow_mut();
        let assets: Vec<_> = schedule
            .slots
            .iter()
            .filter_map(|s| s.asset.as_ref())
            .filter_map(|id| model.library.assets.get(id))
            .filter(|asset| {
                !self.store.thumbnail_path(&asset.id).is_file()
                    && attempted.insert(asset.id.clone())
            })
            .cloned()
            .collect();
        if assets.is_empty() {
            return;
        }
        let store = self.store.clone();
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let _ = gio::spawn_blocking(move || {
                for asset in assets {
                    let _ = rebuild_thumbnail(&store, &asset);
                }
            })
            .await;
            if let Some(ui) = weak.upgrade() {
                ui.repaint_editor();
            }
        });
    }

    fn editor_command(self: &Rc<Self>, command: Command) {
        if self.loading.get()
            || self.busy.get()
            || !self
                .selected_kind()
                .is_some_and(|kind| command.applies_to(kind))
        {
            return;
        }
        match command {
            Command::Changed(_) => {
                self.repaint_editor();
                self.repaint_actions();
            }
            Command::ChooseVideo => self.choose_video(),
            Command::RemoveVideo => self.set_video(None),
            Command::EnableExtension => self.enable_extension(),
            Command::PreviewAt => {
                if !self.setting_preview.get() {
                    self.now.set(false);
                }
                self.repaint_editor();
            }
            Command::PreviewNow => {
                self.now.set(true);
                self.update_preview_time();
                self.repaint_editor();
            }
            Command::Import(phase) => self.pick_files(phase),
            Command::UseImage(phase) => self.pick_asset(phase),
            Command::Remove(phase) => {
                self.edit_images(|schedule| schedule.slot_mut(phase).asset = None)
            }
            Command::Swap(a, b) => self.edit_images(|schedule| schedule.swap_images(a, b)),
        }
    }

    fn edit_images(&self, change: impl FnOnce(&mut ImageSchedule)) {
        if self.busy.get() {
            return;
        }
        if let Some(Collection {
            media: Media::Images(schedule),
            ..
        }) = &mut self.model.borrow_mut().draft
        {
            change(schedule);
        } else {
            return;
        }
        self.repaint_editor();
        self.repaint_actions();
    }

    fn new_collection(self: &Rc<Self>) {
        if self.window.visible_dialog().is_some() {
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some("New Collection"),
            Some(
                "Schedule four images throughout the day, or play one local video with the Daylight Live extension. The collection type can’t be changed later.",
            ),
        );
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("images", kind_label(CollectionKind::Images));
        dialog.add_response("video", kind_label(CollectionKind::Video));
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            let kind = match response {
                "images" => CollectionKind::Images,
                "video" => CollectionKind::Video,
                _ => return,
            };
            if let Some(ui) = weak.upgrade() {
                ui.discard(move |ui| {
                    ui.run(
                        "Creating collection…",
                        move |store| {
                            let id = collections::create_with_kind(&store, kind)?.id;
                            Ok((store.library()?, id))
                        },
                        |ui, result| ui.collection_saved(result),
                    )
                });
            }
        });
        dialog.present(Some(&self.window));
    }

    fn duplicate(self: &Rc<Self>) {
        let Some(id) = self.selected() else {
            return;
        };
        self.run(
            "Duplicating collection…",
            move |store| {
                let id = collections::duplicate(&store, &id)?.id;
                Ok((store.library()?, id))
            },
            |ui, result| ui.collection_saved(result),
        );
    }

    fn save(self: &Rc<Self>) {
        let collection = self
            .model
            .borrow()
            .draft
            .as_ref()
            .map(|draft| self.editor.read(draft));
        let Some(Ok(collection)) = collection else {
            return;
        };
        self.run(
            "Saving collection…",
            move |store| {
                let id = collections::save(&store, collection)?.id;
                Ok((store.library()?, id))
            },
            |ui, result| {
                if result.is_ok() {
                    ui.toast("Collection saved");
                }
                ui.collection_saved(result);
            },
        );
    }

    fn collection_saved(self: &Rc<Self>, result: Result<(Library, Id)>) {
        match result {
            Ok((library, id)) => {
                self.show_library(library, Some(id));
                self.split.set_show_content(true);
            }
            Err(error) => self.error("Could not save the collection", error),
        }
    }

    fn apply(self: &Rc<Self>) {
        if self.busy.get() || self.dirty() {
            return;
        }
        let model = self.model.borrow();
        let Some(draft) = model.draft.as_ref().filter(|draft| draft.is_complete()) else {
            return;
        };
        if model.source_unavailable(draft) {
            return;
        }
        let (id, revision) = (draft.id.clone(), draft.revision);
        let Some(status) = model
            .status
            .as_ref()
            .filter(|status| status.unavailable.is_none())
        else {
            return;
        };
        let hidden = status.hidden;
        let success = match draft.kind() {
            CollectionKind::Images => "Image schedule applied",
            CollectionKind::Video => "Video collection applied · playback requires Daylight Live",
        };
        drop(model);
        let apply = move |ui: &Rc<Self>| {
            ui.run(
                "Applying wallpaper…",
                move |store| {
                    wallpaper::apply(
                        &store,
                        &GnomeDesktop::connect()?,
                        &LocalClock,
                        &id,
                        revision,
                        hidden,
                    )
                },
                move |ui, result| {
                    ui.finish_wallpaper(result, success, "Could not apply the wallpaper");
                    ui.check_live_video();
                },
            );
        };
        if hidden {
            self.confirm("Show the wallpaper?", "GNOME is set to hide it. Apply with Zoom will enable the wallpaper and remember the previous setting.", "Apply with Zoom", false, apply);
        } else {
            apply(self);
        }
    }

    fn realign(self: &Rc<Self>) {
        let model = self.model.borrow();
        let Some(active) = model
            .status
            .as_ref()
            .and_then(|status| status.active.as_ref())
        else {
            return;
        };
        let (id, revision) = (active.collection.clone(), active.revision);
        drop(model);
        self.run(
            "Realigning schedule…",
            move |store| {
                wallpaper::realign(
                    &store,
                    &GnomeDesktop::connect()?,
                    &LocalClock,
                    &id,
                    revision,
                )
            },
            |ui, result| {
                ui.finish_wallpaper(
                    result,
                    "Schedule realigned",
                    "Could not realign the schedule",
                )
            },
        );
    }

    fn restore(self: &Rc<Self>) {
        let partial = self
            .model
            .borrow()
            .status
            .as_ref()
            .is_some_and(|status| status.external_change);
        let restore = move |ui: &Rc<Self>| {
            ui.run(
                "Restoring wallpaper…",
                move |store| wallpaper::restore(&store, &GnomeDesktop::connect()?, partial),
                |ui, result| {
                    ui.finish_wallpaper(
                        result,
                        "Wallpaper settings restored",
                        "Could not restore the wallpaper",
                    )
                },
            )
        };
        if partial {
            self.confirm("The wallpaper was changed outside Daylight", "Restore only settings that are still managed by Daylight. Your other changes will be kept.", "Restore Unchanged Settings", false, restore);
        } else {
            restore(self);
        }
    }

    fn delete(self: &Rc<Self>) {
        let model = self.model.borrow();
        let Some(draft) = model.draft.as_ref() else {
            return;
        };
        let id = draft.id.clone();
        let restore = model
            .status
            .as_ref()
            .is_some_and(|s| s.restorable && s.active.as_ref().is_some_and(|a| a.collection == id));
        let title = format!("Delete “{}”?", draft.name);
        drop(model);
        self.confirm(
            &title,
            if restore {
                "Daylight will restore the settings it still owns before deleting this collection."
            } else {
                "The collection and any unsaved changes will be removed from the library."
            },
            if restore {
                "Restore & Delete"
            } else {
                "Delete Collection"
            },
            true,
            move |ui| {
                ui.run(
                    "Deleting collection…",
                    move |store| {
                        let desktop = GnomeDesktop::connect().ok();
                        wallpaper::delete(
                            &store,
                            desktop
                                .as_ref()
                                .map(|b| b as &dyn daylight::application::ports::Desktop),
                            &id,
                            restore,
                        )?;
                        store.library()
                    },
                    |ui, result| match result {
                        Ok(library) => {
                            ui.show_library(library, None);
                            ui.toast("Collection deleted");
                        }
                        Err(error) => ui.error("Could not delete the collection", error),
                    },
                )
            },
        );
    }

    fn finish_wallpaper(&self, result: Result<()>, success: &str, failure: &str) {
        match result {
            Ok(()) => self.toast(success),
            Err(error) => self.error(failure, error),
        }
    }

    fn choose_video(self: &Rc<Self>) {
        let Some(id) = self.selected().filter(|_| !self.busy.get()) else {
            return;
        };
        let weak = Rc::downgrade(self);
        live_video::chooser().open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let Some(ui) = weak.upgrade() else { return };
            if ui.selected().as_ref() != Some(&id) || ui.busy.get() {
                return;
            }
            let path = match result {
                Ok(file) => live_video::local_path(&file),
                // A portal chooser doesn't always take activation away from the window.
                Err(error) if dialog_cancelled(&error) => return ui.check_live_video(),
                Err(error) => Err(error.into()),
            };
            let path = match path {
                Ok(path) => path,
                Err(error) => return ui.error("Could not choose the video", error),
            };
            ui.run(
                "Checking video file…",
                move |_| {
                    live_video::check_source(&path)
                        .map_err(|error| error.context(path.display()))?;
                    Ok(path)
                },
                |ui, result| match result {
                    Ok(path) => ui.set_video(Some(path)),
                    Err(error) => ui.error("Could not use the video", error),
                },
            );
        });
    }

    fn set_video(self: &Rc<Self>, path: Option<PathBuf>) {
        if self.busy.get() {
            return;
        }
        if let Some(Collection {
            media: Media::Video(video),
            ..
        }) = &mut self.model.borrow_mut().draft
        {
            video.live_video = path;
        } else {
            return;
        }
        self.check_live_video();
        self.repaint_actions();
    }

    fn enable_extension(self: &Rc<Self>) {
        self.run(
            "Enabling the GNOME Shell extension…",
            |_| live::enable_extension(),
            |ui, result| {
                if let Err(error) = result {
                    ui.error("Could not enable the extension", error);
                }
                ui.check_live_video();
            },
        );
    }

    // Check on selection, activation, return to the window and explicit enable only.
    // Neither ordinary draft repaints nor the clock timer should contact GNOME Shell.
    fn check_live_video(self: &Rc<Self>) {
        let path = match &self.model.borrow().draft {
            Some(Collection {
                media: Media::Video(video),
                ..
            }) => video.live_video.clone(),
            _ => return,
        };
        self.editor.live_video.show_source(path.as_deref());
        if self.checking_video.replace(true) {
            self.check_video_again.set(true);
            return;
        }
        let weak = Rc::downgrade(self);
        glib::MainContext::default().spawn_local(async move {
            let source = path.clone();
            let (file, extension) = gio::spawn_blocking(move || {
                (
                    path.as_deref().map_or(Ok(()), live_video::check_source),
                    live::extension_status(),
                )
            })
            .await
            .unwrap_or_else(|_| {
                (
                    Err(Error::new("The file could not be checked.")),
                    Err(Error::new("The status check failed.")),
                )
            });
            if let Some(ui) = weak.upgrade() {
                ui.checking_video.set(false);
                if ui.check_video_again.replace(false) {
                    ui.check_live_video();
                } else if ui.selected_kind() == Some(CollectionKind::Video) {
                    ui.model.borrow_mut().unreadable_video = source.filter(|_| file.is_err());
                    ui.editor.live_video.show_status(file, extension);
                    ui.repaint_actions();
                }
            }
        });
    }

    fn pick_files(self: &Rc<Self>, phase: Option<Phase>) {
        let Some(id) = self.selected() else {
            return;
        };
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        let images = gtk::FileFilter::new();
        images.set_name(Some("JPEG, PNG, WebP and AVIF"));
        for mime in ["image/jpeg", "image/png", "image/webp", "image/avif"] {
            images.add_mime_type(mime);
        }
        let all = gtk::FileFilter::new();
        all.set_name(Some("All files"));
        all.add_pattern("*");
        filters.append(&images);
        filters.append(&all);
        let dialog = gtk::FileDialog::builder()
            .title("Import Images")
            .modal(true)
            .filters(&filters)
            .default_filter(&images)
            .build();
        let weak = Rc::downgrade(self);
        let parent = self.window.clone();
        glib::MainContext::default().spawn_local(async move {
            let files = if phase.is_some() {
                dialog
                    .open_future(Some(&parent))
                    .await
                    .map(|file| vec![file])
            } else {
                dialog
                    .open_multiple_future(Some(&parent))
                    .await
                    .map(|list| {
                        (0..list.n_items())
                            .filter_map(|i| list.item(i).and_downcast::<gio::File>())
                            .collect()
                    })
            };
            let Some(ui) = weak
                .upgrade()
                .filter(|ui| ui.selected().as_ref() == Some(&id))
            else {
                return;
            };
            match files {
                Ok(files) => ui.import_files(files.into_iter().map(|f| f.path()).collect(), phase),
                Err(error) if !dialog_cancelled(&error) => ui.error("Could not open files", error),
                _ => {}
            }
        });
    }

    fn import_files(self: &Rc<Self>, files: Vec<Option<PathBuf>>, phase: Option<Phase>) {
        if files.is_empty()
            || self.busy.get()
            || self.selected_kind() != Some(CollectionKind::Images)
        {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancelled.replace(Some(cancel.clone()));
        self.run(
            "Importing images…",
            move |store| {
                let mut ids = Vec::new();
                let mut errors = Vec::new();
                for path in files {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let result = path
                        .as_deref()
                        .ok_or_else(|| Error::new("Only local images can be imported"))
                        .and_then(|path| import_image(&store, path, &cancel));
                    match result {
                        Ok(asset) => ids.push(asset.id),
                        Err(error) if !cancel.load(Ordering::Relaxed) => {
                            errors.push(error.to_string())
                        }
                        _ => {}
                    }
                }
                Ok((
                    store.library()?,
                    ids,
                    errors,
                    cancel.load(Ordering::Relaxed),
                ))
            },
            move |ui, result| match result {
                Ok((library, ids, errors, cancelled)) => {
                    ui.model.borrow_mut().library = library;
                    let count = ids.len();
                    let mut assigned = 0;
                    ui.edit_images(|schedule| {
                        if let Some(phase) = phase {
                            if let Some(id) = ids.into_iter().next() {
                                schedule.slot_mut(phase).asset = Some(id);
                                assigned = 1;
                            }
                        } else {
                            for (slot, id) in schedule
                                .slots
                                .iter_mut()
                                .filter(|s| s.asset.is_none())
                                .zip(ids)
                            {
                                slot.asset = Some(id);
                                assigned += 1;
                            }
                        }
                    });
                    if let Some(summary) = describe_import(count, assigned, cancelled) {
                        ui.toast(&summary);
                    }
                    if !errors.is_empty() {
                        let mut summary = errors
                            .iter()
                            .take(6)
                            .cloned()
                            .collect::<Vec<_>>()
                            .join("\n\n");
                        if errors.len() > 6 {
                            summary
                                .push_str(&format!("\n\n{} more files failed.", errors.len() - 6));
                        }
                        ui.error("Some images could not be imported", summary);
                    }
                }
                Err(error) => ui.error("Could not import images", error),
            },
        );
    }

    fn pick_asset(self: &Rc<Self>, phase: Phase) {
        let Some(id) = self.selected() else { return };
        let assets: Vec<_> = self
            .model
            .borrow()
            .library
            .assets
            .values()
            .cloned()
            .collect();
        if assets.is_empty() {
            self.toast("Import an image before choosing from the library");
            return;
        }
        let dialog = adw::Dialog::builder()
            .title(format!("Image for {}", phase.label()))
            .content_width(460)
            .content_height(420)
            .build();
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::None);
        list.add_css_class("boxed-list");
        list.set_margin_top(12);
        list.set_margin_bottom(12);
        list.set_margin_start(12);
        list.set_margin_end(12);
        for asset in &assets {
            let row = adw::ActionRow::builder()
                .title(&asset.name)
                .use_markup(false)
                .subtitle(format!("{} × {}", asset.width, asset.height))
                .activatable(true)
                .build();
            let thumbnail = self.store.thumbnail_path(&asset.id);
            if thumbnail.is_file() {
                let picture = gtk::Picture::for_filename(thumbnail);
                picture.set_size_request(52, 36);
                picture.set_content_fit(gtk::ContentFit::Cover);
                row.add_prefix(&picture);
            }
            list.append(&row);
        }
        let weak = Rc::downgrade(self);
        let weak_dialog = dialog.downgrade();
        list.connect_row_activated(move |_, row| {
            if let Some(ui) = weak.upgrade()
                && ui.selected().as_ref() == Some(&id)
                && let Some(asset) = assets.get(row.index() as usize)
            {
                ui.edit_images(|schedule| schedule.slot_mut(phase).asset = Some(asset.id.clone()));
                ui.rebuild_thumbnails();
            }
            if let Some(dialog) = weak_dialog.upgrade() {
                dialog.close();
            }
        });
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&list)
            .build();
        let content = adw::ToolbarView::new();
        content.add_top_bar(&adw::HeaderBar::new());
        content.set_content(Some(&scrolled));
        dialog.set_child(Some(&content));
        dialog.present(Some(&self.window));
    }

    fn discard(self: &Rc<Self>, next: impl FnOnce(&Rc<Self>) + 'static) {
        if self.dirty() {
            self.confirm(
                "Discard unsaved changes?",
                "Changes to this collection have not been saved.",
                "Discard Changes",
                true,
                next,
            );
        } else {
            next(self);
        }
    }

    fn confirm(
        self: &Rc<Self>,
        title: &str,
        detail: &str,
        label: &str,
        destructive: bool,
        action: impl FnOnce(&Rc<Self>) + 'static,
    ) {
        let dialog = adw::AlertDialog::new(Some(title), Some(detail));
        dialog.add_response("cancel", "Cancel");
        dialog.add_response("confirm", label);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.set_response_appearance(
            "confirm",
            if destructive {
                adw::ResponseAppearance::Destructive
            } else {
                adw::ResponseAppearance::Suggested
            },
        );
        let weak = Rc::downgrade(self);
        let action = RefCell::new(Some(action));
        dialog.connect_response(Some("confirm"), move |_, _| {
            if let (Some(ui), Some(action)) = (weak.upgrade(), action.take()) {
                action(&ui);
            }
        });
        dialog.present(Some(&self.window));
    }

    fn error(&self, title: &str, error: impl std::fmt::Display) {
        let dialog = adw::AlertDialog::new(Some(title), Some(&error.to_string()));
        dialog.add_response("close", "Close");
        dialog.set_close_response("close");
        dialog.present(Some(&self.window));
    }

    fn toast(&self, message: &str) {
        self.toasts.add_toast(adw::Toast::new(message));
    }
}

fn dialog_cancelled(error: &glib::Error) -> bool {
    error.matches(gtk::DialogError::Dismissed)
        || error.matches(gtk::DialogError::Cancelled)
        || error.matches(gio::IOErrorEnum::Cancelled)
}

fn describe_import(count: usize, assigned: usize, cancelled: bool) -> Option<String> {
    if cancelled {
        Some(format!("Import cancelled · {count} completed"))
    } else if count > assigned {
        Some(format!(
            "{count} imported · {assigned} assigned. Use Imported Image to assign the rest."
        ))
    } else if count > 0 {
        Some(if count == 1 {
            "Image imported".into()
        } else {
            format!("{count} images imported")
        })
    } else {
        None
    }
}

fn kind_label(kind: CollectionKind) -> &'static str {
    match kind {
        CollectionKind::Images => "Image Collection",
        CollectionKind::Video => "Video Collection",
    }
}

fn collection_status(collection: &Collection, status: Option<&Status>) -> &'static str {
    if let Some(status) = status
        && let Some(active) = &status.active
        && active.collection == collection.id
    {
        if status.unavailable.is_some() {
            "Previously applied"
        } else if status.interrupted {
            "Wallpaper update interrupted"
        } else if status.external_change {
            "Changed outside Daylight"
        } else {
            match (collection.kind(), active.revision == collection.revision) {
                (CollectionKind::Images, true) => "Active",
                (CollectionKind::Images, false) => "Active · older revision",
                (CollectionKind::Video, true) => "Applied",
                (CollectionKind::Video, false) => "Applied · older revision",
            }
        }
    } else if collection.is_complete() {
        kind_label(collection.kind())
    } else {
        match collection.kind() {
            CollectionKind::Images => "Image Collection · Draft",
            CollectionKind::Video => "Video Collection · Draft",
        }
    }
}
