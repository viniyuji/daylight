mod ui;

use adw::prelude::*;
use daylight::APP_ID;

fn main() -> glib::ExitCode {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        println!("Daylight {}", env!("CARGO_PKG_VERSION"));
        return glib::ExitCode::SUCCESS;
    }

    gio::resources_register_include!("daylight.gresource")
        .expect("register compiled Daylight resources");
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        glib::set_application_name("Daylight");
        let provider = gtk::CssProvider::new();
        provider.load_from_resource("/io/github/viniyuji/Daylight/style.css");
        if let Some(display) = gtk::gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &display,
                &provider,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    app.connect_activate(|app| {
        if let Some(window) = app.active_window() {
            window.present();
        } else {
            ui::open(app);
        }
    });
    app.set_accels_for_action("win.save", &["<Primary>s"]);
    app.set_accels_for_action("win.new", &["<Primary>n"]);
    app.run()
}
