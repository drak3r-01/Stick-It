fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("user interface");

    // Icon and manifest (per-monitor DPI, modern controls) of the Windows executable.
    let built_on_windows = std::env::var("HOST").is_ok_and(|host| host.contains("windows"));
    let built_for_windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|system| system == "windows");
    if built_on_windows && built_for_windows {
        println!("cargo:rerun-if-changed=assets/logo/app.ico");
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/logo/app.ico");
        resource.set_manifest(include_str!("assets/app.manifest"));
        resource.compile().expect("Windows resources");
    }
}
