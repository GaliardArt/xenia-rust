slint::include_modules!();

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    if let Err(error) = run() {
        log::error!("Dashboard startup failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), slint::PlatformError> {
    log::info!("Starting Xenia Dashboard");
    let window = MainWindow::new()?;
    log::info!("Dashboard window initialized");
    window.run()
}
