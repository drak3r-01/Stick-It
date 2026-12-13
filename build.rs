// Icône + manifeste (DPI, contrôles modernes) dans l'exécutable Windows.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|t| t == "windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/logo/app.ico");
        r.set_manifest(include_str!("assets/app.manifest"));
        r.compile().expect("ressources Windows");
    }
}
