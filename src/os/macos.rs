use super::unix::*;
use crate::app::{App, Event, MenuId, MenuItem, Poster, Shell, View};
use crate::{config, icon};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, OnceLock};
use tray_icon::menu::{Menu, MenuEvent, MenuItem as Item, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
use winit::window::WindowId;

/// Finder나 로그인 항목으로 실행하면 PATH가 최소값이라 로그인 셸의 값을 쓴다.
pub fn search_path() -> Option<OsString> {
    static PATH: OnceLock<Option<OsString>> = OnceLock::new();
    PATH.get_or_init(|| {
        let shell = std::env::var_os("SHELL").unwrap_or_else(|| "/bin/zsh".into());
        let out = Command::new(shell)
            .args(["-lc", "printf '\\n%s' \"$PATH\""])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok();
        let path = out.and_then(|o| String::from_utf8(o.stdout).ok()?.lines().last().map(str::to_owned));
        path.filter(|p| p.contains('/'))
            .map(OsString::from)
            .or_else(|| std::env::var_os("PATH"))
    })
    .clone()
}

pub fn system_is_korean() -> bool {
    // 출력 예: ( "ko-KR", "en-US" )
    let out = Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output();
    out.is_ok_and(|o| {
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        text.trim_start_matches(|c: char| !c.is_ascii_alphabetic())
            .starts_with("ko")
    })
}

pub fn open_url(url: &str) {
    let _ = Command::new("/usr/bin/open").arg(url).status();
}

pub fn open_terminal(dir: &Path, exe: &Path, args: &[&str], _: Poster) -> io::Result<()> {
    let script = terminal_script(dir, exe, args)?;
    spawn_detached(Command::new("/usr/bin/open").args(["-a", "Terminal"]).arg(script))
}

fn agent_file() -> PathBuf {
    config::home().join("Library/LaunchAgents/relay-tray.plist")
}

fn agent_text() -> io::Result<String> {
    let exe = std::env::current_exe()?;
    let exe = exe
        .to_string_lossy()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>relay-tray</string>
<key>ProgramArguments</key><array><string>{exe}</string><string>--autostart</string></array>
<key>RunAtLoad</key><true/>
<key>LimitLoadToSessionType</key><string>Aqua</string>
</dict></plist>
"#
    ))
}

pub fn autostart_enabled() -> bool {
    agent_text().is_ok_and(|t| std::fs::read_to_string(agent_file()).is_ok_and(|f| f == t))
}

pub fn set_autostart(on: bool) -> io::Result<()> {
    write_or_remove(&agent_file(), if on { Some(agent_text()?) } else { None })
}

struct Tray {
    icon: TrayIcon,
    quit: bool,
}

impl Shell for Tray {
    fn show(&mut self, view: &View) {
        const SIZE: u32 = 44;
        if let Ok(icon) = Icon::from_rgba(icon::tray(SIZE, view.status.color()), SIZE, SIZE) {
            let _ = self.icon.set_icon(Some(icon));
        }
        let _ = self.icon.set_tooltip(Some(&view.tip));
        let menu = Menu::new();
        for item in view.menu() {
            let _ = match item {
                MenuItem::Line => menu.append(&PredefinedMenuItem::separator()),
                MenuItem::Label(t) => menu.append(&Item::new(t, false, None)),
                MenuItem::Item(id, t, on) => menu.append(&Item::with_id((id as usize).to_string(), t, on, None)),
            };
        }
        self.icon.set_menu(Some(Box::new(menu)));
    }

    fn notify(&mut self, title: &str, text: &str) {
        // 문구를 스크립트에 끼워 넣지 않고 인자로 넘긴다.
        let script = "on run a\ndisplay notification (item 2 of a) with title (item 1 of a)\nend run";
        let _ = spawn_detached(Command::new("/usr/bin/osascript").args(["-e", script, title, text]));
    }

    fn quit(&mut self) {
        self.quit = true;
    }
}

struct Runner {
    start: Option<(Poster, Receiver<Event>, bool)>,
    app: Option<App<Tray>>,
}

impl ApplicationHandler<()> for Runner {
    fn resumed(&mut self, _: &ActiveEventLoop) {
        // 상태 표시줄 아이콘은 이벤트 루프가 시작된 뒤에 만들어야 한다.
        if let Some((poster, rx, open_ui)) = self.start.take()
            && let Ok(icon) = TrayIconBuilder::new().build()
        {
            self.app = Some(App::new(Tray { icon, quit: false }, poster, rx, open_ui));
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(app) = &mut self.app else { return };
        let next = app.handle();
        if app.shell().quit {
            event_loop.exit();
        }
        event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        if let Some(app) = &mut self.app {
            app.shutdown();
        }
    }
}

pub fn run(open_ui: bool) {
    let Some(listener) = single_instance(open_ui) else {
        return;
    };
    let Ok(event_loop) = EventLoop::with_user_event()
        .with_activation_policy(ActivationPolicy::Accessory)
        .build()
    else {
        return;
    };
    let proxy = event_loop.create_proxy();
    let (poster, rx) = Poster::new(move || {
        let _ = proxy.send_event(());
    });
    listen(listener, poster.clone());
    let menu_poster = poster.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
        let all = [
            MenuId::Open,
            MenuId::Web,
            MenuId::Toggle,
            MenuId::Restart,
            MenuId::Login,
            MenuId::Update,
            MenuId::Quit,
        ];
        if let Some(id) = all.into_iter().find(|id| e.id().0 == (*id as usize).to_string()) {
            menu_poster.post(Event::Menu(id));
        }
    })));
    let _ = event_loop.run_app(&mut Runner {
        start: Some((poster, rx, open_ui)),
        app: None,
    });
}
