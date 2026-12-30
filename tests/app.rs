//! 실제 트레이 앱을 가짜 `claude`와 함께 띄우고 강제 종료해, 릴레이가 남지 않는지 확인한다.
//! Windows에서는 `claude.exe`를 대신할 스크립트를 쓸 수 없어 `orphans.rs`로만 시험한다.
#![cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const CLAUDE: &str = r#"#!/bin/sh
case "$*" in
  *remote-control*)
    trap 'exit 0' INT
    sleep 300 &
    echo "$$ $! $PPID" > "$HOME/pids.tmp"
    mv "$HOME/pids.tmp" "$HOME/pids"
    echo "·✔︎· Ready · test · main"
    while :; do sleep 1; done ;;
  *auth*) echo '{"loggedIn":true}' ;;
  *) echo "2.1.0 (Claude Code)" ;;
esac
"#;

struct App {
    home: PathBuf,
    tray: Child,
    relay: Vec<u32>,
    guard: u32,
}

fn ps(args: &[&str]) -> String {
    let out = Command::new("ps").args(args).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn alive(pid: u32) -> bool {
    let stat = ps(&["-o", "stat=", "-p", &pid.to_string()]);
    !stat.trim().is_empty() && !stat.trim().starts_with('Z')
}

fn kill(signal: &str, pids: &[u32]) {
    let pids = pids.iter().map(u32::to_string);
    assert!(Command::new("kill").arg(signal).args(pids).status().unwrap().success());
}

fn wait(what: &str, seconds: u64, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(seconds), "시간 초과: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

impl App {
    fn start(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("rt-{name}-{}", std::process::id()));
        let bin = home.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("claude"), CLAUDE).unwrap();
        std::fs::set_permissions(bin.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir_all(home.join(".relay-tray")).unwrap();
        std::fs::write(
            home.join(".relay-tray/config.json"),
            format!(r#"{{"relay_dir":"{}"}}"#, home.display()),
        )
        .unwrap();
        Self::launch(home)
    }

    fn launch(home: PathBuf) -> Self {
        let pids = home.join("pids");
        let _ = std::fs::remove_file(&pids);
        let tray = Command::new(env!("CARGO_BIN_EXE_relay-tray"))
            .arg("--autostart")
            .env("HOME", &home)
            .env_remove("RELAY_TRAY_HOME")
            .stdin(Stdio::null())
            .spawn()
            .unwrap();
        wait("릴레이 시작", 30, || pids.exists());
        let text = std::fs::read_to_string(&pids).unwrap();
        let mut relay: Vec<u32> = text.split_whitespace().map(|p| p.parse().unwrap()).collect();
        let guard = relay.pop().unwrap();
        assert!(relay.iter().all(|p| alive(*p)) && alive(guard) && guard != tray.id());
        Self {
            home,
            tray,
            relay,
            guard,
        }
    }

    /// 보조 감시 프로세스
    fn sentinel(&self) -> u32 {
        let all = ps(&["-A", "-o", "pid=,ppid=,command="]);
        let mut found = all.lines().filter(|l| l.contains("relay-sentinel")).filter_map(|l| {
            let mut n = l.split_whitespace().map(|v| v.parse::<u32>().ok());
            Some((n.next()??, n.next()??))
        });
        found
            .find(|(_, parent)| *parent == self.guard)
            .expect("보조 감시가 없다")
            .0
    }

    fn assert_clean(mut self) {
        let _ = self.tray.wait();
        wait("릴레이 정리", 15, || !self.relay.iter().any(|p| alive(*p)));
        wait("감시 프로세스 종료", 5, || !alive(self.guard));
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

#[test]
fn tray_terminated() {
    let app = App::start("term");
    kill("-TERM", &[app.tray.id()]);
    app.assert_clean();
}

#[test]
fn tray_killed() {
    let app = App::start("kill");
    kill("-KILL", &[app.tray.id()]);
    app.assert_clean();
}

#[test]
fn tray_and_guard_killed() {
    let app = App::start("both");
    kill("-KILL", &[app.tray.id(), app.guard]);
    app.assert_clean();
}

/// 정리할 프로세스가 하나도 남지 않은 경우. 다음에 앱을 켤 때 정리되어야 한다.
#[test]
fn everything_killed_then_restarted() {
    let mut app = App::start("all");
    kill("-KILL", &[app.tray.id(), app.guard, app.sentinel()]);
    app.tray.wait().unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        app.relay.iter().any(|p| alive(*p)),
        "남은 릴레이가 없어 시험이 되지 않는다"
    );

    let next = App::launch(app.home.clone());
    assert!(!app.relay.iter().any(|p| alive(*p)), "이전 릴레이가 남았다");
    kill("-TERM", &[next.tray.id()]);
    next.assert_clean();
}
