#![windows_subsystem = "windows"]

mod app;
mod auth;
mod config;
mod i18n;
mod icon;
mod os;
mod proto;
mod relay;
mod ui;

fn main() {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--ui") => ui::run(),
        // 자식 프로세스에 종료 신호를 보내는 내부용 도우미
        #[cfg(windows)]
        Some("--stop") => {
            if let Some(pid) = args.next().and_then(|p| p.parse().ok()) {
                os::send_ctrl_c(pid);
            }
        }
        // 승인·로그인용 터미널이 끝났음을 알리는 내부용 신호
        #[cfg(unix)]
        Some("--terminal-closed") => drop(os::signal("terminal-closed")),
        Some("--autostart") => os::run(false),
        _ => os::run(true),
    }
}
