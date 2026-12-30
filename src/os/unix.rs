//! macOS와 Linux가 함께 쓰는 부분
use crate::app::{Event, Poster};
use crate::config;
use crate::relay::thread;
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;

pub const CLAUDE_NAMES: [&str; 1] = ["claude"];

pub fn hide_console(_: &mut Command) {}

pub fn allow_focus(_: u32) {}

pub fn prepare_relay(cmd: &mut Command) {
    cmd.process_group(0);
    // 트레이가 비정상 종료되면 커널이 릴레이에 정상 종료 신호를 보낸다. macOS에는 같은 기능이 없다.
    #[cfg(target_os = "linux")]
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGINT);
            Ok(())
        });
    }
}

/// 릴레이와 그 세션들이 속한 프로세스 그룹
pub struct Group(libc::pid_t);

impl Group {
    pub fn new(child: &Child) -> io::Result<Self> {
        Ok(Self(child.id() as libc::pid_t))
    }

    fn signal(&self, signal: libc::c_int) -> bool {
        unsafe { libc::killpg(self.0, signal) == 0 }
    }

    pub fn interrupt(&self) -> bool {
        self.signal(libc::SIGINT)
    }

    pub fn stop_now(&self) {
        self.interrupt();
        for _ in 0..30 {
            if !self.signal(0) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        self.kill();
    }

    pub fn kill(&self) {
        self.signal(libc::SIGKILL);
    }
}

pub fn clock() -> String {
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        libc::localtime_r(&now, &mut t);
        format!("{:02}:{:02}:{:02}", t.tm_hour, t.tm_min, t.tm_sec)
    }
}

fn socket() -> PathBuf {
    config::dir().join("tray.sock")
}

/// 실행 중인 트레이에 신호를 보낸다. 받을 트레이가 없으면 실패한다.
pub fn signal(message: &str) -> io::Result<()> {
    UnixStream::connect(socket())?.write_all(message.as_bytes())
}

/// 이미 실행 중이면 그쪽 창을 열게 하고 None을 돌려준다.
pub fn single_instance(open_ui: bool) -> Option<UnixListener> {
    if signal(if open_ui { "open" } else { "" }).is_ok() {
        return None;
    }
    let path = socket();
    let _ = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(config::dir());
    let _ = std::fs::remove_file(&path);
    UnixListener::bind(path).ok()
}

pub fn listen(listener: UnixListener, poster: Poster) {
    thread(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let mut text = String::new();
            let _ = stream.take(64).read_to_string(&mut text);
            match text.as_str() {
                "open" => poster.post(Event::Open),
                "terminal-closed" => poster.post(Event::TerminalClosed),
                _ => {}
            }
        }
    });
}

pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// 터미널에서 돌릴 스크립트. 터미널 앱마다 종료를 기다리는 방법이 달라 끝나면 소켓으로 알린다.
pub fn terminal_script(dir: &Path, exe: &Path, args: &[&str]) -> io::Result<PathBuf> {
    let me = std::env::current_exe()?;
    let path = config::dir().join("terminal.command");
    let q = |p: &Path| quote(&p.to_string_lossy());
    let text = format!(
        "#!/bin/sh\nunset CLAUDECODE CLAUDE_CODE_ENTRYPOINT\ncd {} || exit 1\n{} {} || {{ printf '\\nEnter: '; read -r _; }}\n{} --terminal-closed\n",
        q(dir),
        q(exe),
        args.join(" "),
        q(&me)
    );
    let _ = std::fs::remove_file(&path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o700)
        .open(&path)?;
    file.write_all(text.as_bytes())?;
    Ok(path)
}

/// 끝난 자식이 좀비로 남지 않게 기다려 준다.
pub fn spawn_detached(cmd: &mut Command) -> io::Result<()> {
    let mut child = cmd.spawn()?;
    thread(move || drop(child.wait()));
    Ok(())
}

pub fn write_or_remove(path: &Path, text: Option<String>) -> io::Result<()> {
    match text {
        Some(text) => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(path, text)
        }
        None => match std::fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn quotes_shell_text() {
        assert_eq!(super::quote("/a b/it's"), r"'/a b/it'\''s'");
    }
}
