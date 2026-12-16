fn main() {
    let cfg = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", cfg).expect("compilation de l'interface");
    // Icône + manifeste (DPI par écran, contrôles modernes) dans l'exécutable Windows.
    let windows_host = std::env::var("HOST").is_ok_and(|h| h.contains("windows"));
    if windows_host && std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|t| t == "windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/logo/app.ico");
        r.set_manifest(include_str!("assets/app.manifest"));
        r.compile().expect("ressources Windows");
    }
}
