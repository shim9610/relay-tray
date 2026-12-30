use super::unix::*;
use crate::app::{App, Event, MenuItem, Poster, Shell, View};
use crate::i18n::tr;
use crate::{config, icon};
use ksni::blocking::{Handle, TrayMethods};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Instant;

pub fn search_path() -> Option<OsString> {
    std::env::var_os("PATH")
}

pub fn system_is_korean() -> bool {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .is_some_and(|v| v.starts_with("ko"))
}

pub fn open_url(url: &str) {
    let _ = Command::new("xdg-open").arg(url).status();
}

pub fn open_terminal(dir: &Path, exe: &Path, args: &[&str], _: Poster) -> io::Result<()> {
    let script = terminal_script(dir, exe, args)?;
    let custom = std::env::var("TERMINAL").ok().filter(|t| !t.is_empty());
    let known = [
        ("x-terminal-emulator", "-e"),
        ("gnome-terminal", "--"),
        ("konsole", "-e"),
        ("kitty", ""),
        ("alacritty", "-e"),
        ("foot", ""),
        ("xterm", "-e"),
    ];
    for (name, flag) in custom.iter().map(|t| (t.as_str(), "-e")).chain(known) {
        let mut cmd = Command::new(name);
        if !flag.is_empty() {
            cmd.arg(flag);
        }
        match spawn_detached(cmd.arg(&script)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            result => return result,
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        tr!(
            "터미널 앱을 찾을 수 없습니다. TERMINAL 환경 변수로 지정하세요.",
            "No terminal app found. Set the TERMINAL environment variable."
        ),
    ))
}

fn desktop_file() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| config::home().join(".config"))
        .join("autostart/relay-tray.desktop")
}

fn desktop_text() -> io::Result<String> {
    let exe = config::exe()?;
    // Exec 값은 따옴표 안에서 \ " ` $를 이스케이프하고 %는 두 번 쓴다.
    let exe: String = exe
        .to_string_lossy()
        .chars()
        .flat_map(|c| match c {
            '\\' => vec!['\\', '\\', '\\', '\\'],
            '"' | '`' | '$' => vec!['\\', '\\', c],
            '%' => vec!['%', '%'],
            c => vec![c],
        })
        .collect();
    Ok(format!(
        "[Desktop Entry]\nType=Application\nName=Relay Tray\nExec=\"{exe}\" --autostart\nX-GNOME-Autostart-enabled=true\n"
    ))
}

pub fn autostart_enabled() -> bool {
    desktop_text().is_ok_and(|t| std::fs::read_to_string(desktop_file()).is_ok_and(|f| f == t))
}

pub fn set_autostart(on: bool) -> io::Result<()> {
    write_or_remove(&desktop_file(), if on { Some(desktop_text()?) } else { None })
}

struct Item {
    view: Option<View>,
    poster: Poster,
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "relay-tray".into()
    }

    fn title(&self) -> String {
        self.view
            .as_ref()
            .map_or_else(|| "Relay Tray".into(), |v| v.tip.clone())
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let Some(view) = &self.view else { return Vec::new() };
        [24u32, 48]
            .into_iter()
            .map(|size| {
                let mut data = icon::tray(size, view.status.color());
                data.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.rotate_right(1)); // RGBA → ARGB
                ksni::Icon {
                    width: size as i32,
                    height: size as i32,
                    data,
                }
            })
            .collect()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.title(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _: i32, _: i32, _: Option<String>) {
        self.poster.post(Event::Open);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        let Some(view) = &self.view else { return Vec::new() };
        view.menu()
            .into_iter()
            .map(|item| match item {
                MenuItem::Line => ksni::MenuItem::Separator,
                MenuItem::Label(label) => StandardItem {
                    label,
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                MenuItem::Item(id, label, enabled) => StandardItem {
                    label: label.into(),
                    enabled,
                    activate: Box::new(move |t: &mut Self, _| t.poster.post(Event::Menu(id))),
                    ..Default::default()
                }
                .into(),
            })
            .collect()
    }
}

struct Tray {
    handle: Option<Handle<Item>>,
    quit: bool,
}

impl Shell for Tray {
    fn show(&mut self, view: &View) {
        if let Some(handle) = &self.handle {
            let view = view.clone();
            handle.update(move |t| t.view = Some(view));
        }
    }

    fn notify(&mut self, title: &str, text: &str) {
        let _ = spawn_detached(Command::new("notify-send").args(["-a", "Relay Tray", "--", title, text]));
    }

    fn quit(&mut self) {
        self.quit = true;
    }
}

pub fn run(open_ui: bool) {
    let Some(listener) = single_instance(open_ui) else {
        return;
    };
    let (wake, woken) = channel();
    let (poster, rx) = Poster::new(move || {
        let _ = wake.send(());
    });
    listen(listener, poster.clone());
    // 로그인 직후에는 패널이 아직 없을 수 있으므로 나타날 때까지 기다리게 한다.
    let handle = Item {
        view: None,
        poster: poster.clone(),
    }
    .assume_sni_available(true)
    .spawn()
    .ok();
    // 트레이를 쓸 수 없는 환경에서는 창으로라도 조작할 수 있게 한다.
    let open_ui = open_ui || handle.is_none();
    let mut app = App::new(Tray { handle, quit: false }, poster, rx, open_ui);
    loop {
        let next = app.handle();
        if app.shell().quit {
            break;
        }
        let result = match next {
            Some(at) => woken.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => woken.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        if result == Err(RecvTimeoutError::Disconnected) {
            break;
        }
    }
    app.shutdown();
}
