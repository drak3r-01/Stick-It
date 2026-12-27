//! Diagnostic output on stderr, enabled by the `STICKIT_PROFILE` environment variable (used by the Windows bench).
use crate::storage::local_state;
use std::sync::OnceLock;
use std::time::Instant;

pub fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("STICKIT_PROFILE").is_some())
}

/// Prints a message with the time elapsed since the first one, to follow the order of window and paint events.
pub fn trace(message: std::fmt::Arguments) {
    static START: OnceLock<Instant> = OnceLock::new();
    if enabled() {
        eprintln!("{:>7.1} ms {message}", START.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0);
    }
}

/// After a crash, saves what can be, and leaves a report on this computer (it is not sent anywhere): on Windows, nothing
/// else would tell what happened.
pub fn report_crashes() {
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |crash| {
        print(crash);
        let (version, system) = (env!("CARGO_PKG_VERSION"), std::env::consts::OS);
        local_state::save_crash_report(&format!("Stick-It {version} ({system})\n{crash}\n"));
        crate::app::App::rescue_notes();
    }));
}
