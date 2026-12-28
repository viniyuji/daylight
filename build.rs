fn main() {
    if std::env::var_os("CARGO_FEATURE_DESKTOP").is_none() {
        return;
    }

    for path in ["data/daylight.gresource.xml", "data/style.css", "data/ui"] {
        println!("cargo:rerun-if-changed={path}");
    }
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    let status = std::process::Command::new("glib-compile-resources")
        .arg("--sourcedir=data")
        .arg("--target")
        .arg(output.join("daylight.gresource"))
        .arg("data/daylight.gresource.xml")
        .status()
        .expect("install glib-compile-resources (libglib2.0-dev-bin on Ubuntu)");
    assert!(status.success(), "glib-compile-resources failed");
}
