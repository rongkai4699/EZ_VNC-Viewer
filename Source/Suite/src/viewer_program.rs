mod account_details_ui;
mod ad_access;
mod ad_protocol;
mod app;
mod audio;
mod book;
mod config_file;
mod connection_success;
mod entry_ui;
mod gallery_cache;
mod group_ui;
mod l10n;
mod language;
mod logging;
mod manager_style;
mod native_ui;
mod profile_clipboard;
mod profile_transfer;
mod quick_connect;
mod rfb;
mod security;
mod session;
mod single_instance;
mod sso;
mod thumbnails;
mod tickets;
mod transfer_ui;
mod viewer_launch;
mod viewer_log;
mod viewer_preferences;
mod viewer_ui;
mod wire;
fn default_config() -> Result<serde_json::Value, String> {
    serde_json::from_str(include_str!(concat!(
        env!("OUT_DIR"),
        "/default-viewer.json"
    )))
    .map_err(|error| error.to_string())
}
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let progress = viewer_launch::Reporter::new(args.iter().any(|arg| arg == "--launch-progress"));
    let result = (|| -> Result<(), String> {
        let interactive = !args.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "--direct-ip" | "--session" | "--audio-probe" | "--native-probe"
            )
        });
        let initializer = interactive.then_some(default_config as config_file::InitialConfig);
        let spec = app::AppSpec::load(&args, initializer)?;
        crate::language::initialize(&spec.dir);
        if app::is_ad_viewer()
            && args.iter().any(|arg| {
                [
                    "--direct-ip",
                    "--session",
                    "--audio-probe",
                    "--native-probe",
                ]
                .contains(&arg.as_str())
            })
        {
            if !args.iter().any(|arg| arg == "--ad-session") {
                return Err("請透過 VncADViewer 管理器開啟連線".into());
            }
            ad_access::initialize_session(&spec)?;
        }
        if let Some(i) = args.iter().position(|arg| arg == "--direct-ip") {
            let host = args.get(i + 1).ok_or("請輸入 VNC Server IP。")?;
            let port = if let Some(i) = args.iter().position(|arg| arg == "--direct-port") {
                args.get(i + 1)
                    .ok_or("VNC 連接埠無效。")?
                    .parse::<u16>()
                    .map_err(|_| "VNC 連接埠無效。")?
            } else {
                5900
            };
            return session::run_direct(spec, host, port, &progress);
        }
        for flag in ["--session", "--audio-probe", "--native-probe"] {
            if let Some(i) = args.iter().position(|a| a == flag) {
                let id = args.get(i + 1).ok_or("Missing connection ID")?;
                return session::run(spec, id, flag == "--audio-probe", &progress);
            }
        }
        viewer_ui::run(spec)
    })();
    if let Err(error) = result {
        if let Ok(spec) = app::AppSpec::load(&args, None) {
            spec.log(&error);
        }
        if !args.iter().any(|a| a == "--audio-probe")
            && !progress.send(viewer_launch::Event::Failed(error.clone()))
        {
            native_ui::message("VNC Viewer", &error);
        }
        std::process::exit(1);
    }
}
