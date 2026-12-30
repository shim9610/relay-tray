#![windows_subsystem = "windows"]

mod app;
mod auth;
mod config;
mod guard;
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
        // 릴레이를 대신 띄우고, 트레이가 사라지면 정리한다.
        Some("--guard") => std::process::exit(guard::run(std::env::args_os().skip(2))),
        // 설치 프로그램이 파일을 바꾸기 전에 실행 중인 앱을 정상 종료시킨다.
        #[cfg(windows)]
        Some("--quit") => std::process::exit(i32::from(!os::quit_running())),
        // 승인·로그인용 터미널이 끝났음을 알리는 내부용 신호
        #[cfg(unix)]
        Some("--terminal-closed") => drop(os::signal("terminal-closed")),
        Some("--autostart") => os::run(false),
        _ => os::run(true),
    }
}
