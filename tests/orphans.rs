//! 앱이 어떻게 끝나든 릴레이가 남지 않는지 실제 프로세스로 확인한다.
//! 가짜 릴레이는 손자 프로세스를 하나 띄우고 오래 기다린다.
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Case {
    home: PathBuf,
    guard: Child,
    /// 릴레이와 그 하위 프로세스
    pids: Vec<u32>,
}

fn home(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("relay-tray-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
fn fake_relay(home: &std::path::Path, stubborn: bool) -> Command {
    use std::os::unix::fs::PermissionsExt;
    let path = home.join("fake-claude");
    let trap = if stubborn {
        "trap '' INT TERM"
    } else {
        "trap 'exit 0' INT"
    };
    std::fs::write(
        &path,
        format!("#!/bin/sh\n{trap}\nsleep 300 &\necho $$ $!\nwhile :; do sleep 1; done\n"),
    )
    .unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    guard(home, path, &[])
}

#[cfg(windows)]
fn fake_relay(home: &std::path::Path, stubborn: bool) -> Command {
    let ignore = if stubborn {
        r#"Add-Type -Name K -Namespace W -MemberDefinition '[DllImport("kernel32.dll")] public static extern bool SetConsoleCtrlHandler(IntPtr h, bool add);'; [void][W.K]::SetConsoleCtrlHandler([IntPtr]::Zero, $true);"#
    } else {
        ""
    };
    let script = home.join("fake.ps1");
    let text = format!(
        "{ignore}$c=Start-Process ping -ArgumentList '-n','300','127.0.0.1' -PassThru -NoNewWindow -RedirectStandardOutput '{}'\n\"$PID $($c.Id)\"\n[Console]::Out.Flush()\nwhile(1){{Start-Sleep 1}}",
        home.join("ping.txt").display()
    );
    std::fs::write(&script, text).unwrap();
    let script = script.to_str().unwrap().to_owned();
    guard(
        home,
        "powershell.exe".into(),
        &["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", &script],
    )
}

fn guard(home: &std::path::Path, program: PathBuf, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_relay-tray"));
    cmd.arg("--guard").arg(program).args(args).env("RELAY_TRAY_HOME", home);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    cmd
}

fn start(name: &str, stubborn: bool) -> Case {
    let home = home(name);
    let mut guard = fake_relay(&home, stubborn).spawn().unwrap();
    let mut line = String::new();
    let mut out = BufReader::new(guard.stdout.take().unwrap());
    while !line.starts_with(|c: char| c.is_ascii_digit()) {
        line.clear();
        assert!(out.read_line(&mut line).unwrap() > 0, "가짜 릴레이가 시작되지 않았다");
    }
    let pids: Vec<u32> = line.split_whitespace().map(|p| p.parse().unwrap()).collect();
    assert_eq!(pids.len(), 2);
    assert!(pids.iter().all(|p| alive(*p)));
    Case { home, guard, pids }
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let stat = String::from_utf8_lossy(&out.stdout);
    !stat.trim().is_empty() && !stat.trim().starts_with('Z')
}

#[cfg(windows)]
fn alive(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/NH", "/FI", &format!("PID eq {pid}")])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout)
        .split_whitespace()
        .any(|w| w == pid.to_string())
}

impl Case {
    fn assert_gone(mut self, within: u64) {
        let start = Instant::now();
        while self.pids.iter().any(|p| alive(*p)) {
            assert!(
                start.elapsed() < Duration::from_secs(within),
                "릴레이가 남았다: {:?}",
                self.pids
            );
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.guard.wait();
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// 트레이가 강제 종료되면 OS가 파이프를 닫는 것과 같은 상황
#[test]
fn tray_dies() {
    let mut case = start("tray", false);
    drop(case.guard.stdin.take());
    case.assert_gone(6);
}

#[test]
fn relay_ignores_interrupt() {
    let mut case = start("stubborn", true);
    let start = Instant::now();
    drop(case.guard.stdin.take());
    case.assert_gone(15);
    assert!(
        start.elapsed() > Duration::from_secs(5),
        "신호를 무시하지 않아 강제 종료를 시험하지 못했다"
    );
}

/// 감시 프로세스가 강제 종료된 경우
#[test]
fn guard_dies() {
    let mut case = start("guard", false);
    case.guard.kill().unwrap();
    case.assert_gone(12);
}

#[test]
fn guard_dies_and_relay_ignores_interrupt() {
    let mut case = start("guard-stubborn", true);
    case.guard.kill().unwrap();
    case.assert_gone(15);
}

#[test]
fn relay_exits_by_itself() {
    let mut case = start("exit", false);
    let pid = case.pids[0].to_string();
    #[cfg(windows)]
    Command::new("taskkill").args(["/F", "/PID", &pid]).output().unwrap();
    #[cfg(unix)]
    Command::new("kill").args(["-9", &pid]).output().unwrap();
    case.guard.wait().unwrap();
    case.assert_gone(5);
}
