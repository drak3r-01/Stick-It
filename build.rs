// Icône de l'exécutable Windows (compilé nativement sous Windows, comme dans le workflow de release).
fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|t| t == "windows") {
        winresource::WindowsResource::new().set_icon("assets/logo/app.ico").compile().expect("icône exe");
    }
}
