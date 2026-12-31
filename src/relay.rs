//! `claude remote-control` 프로세스 실행과 출력 해석.
use crate::config::{Config, home};
use crate::i18n::{tr, trf};
use crate::os;
use crate::proto::Status;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

pub const MAX_FAILURES: u32 = 5;
/// 이 시간 이상 정상 연결됐다면 연속 실패로 세지 않는다.
pub const HEALTHY: Duration = Duration::from_secs(60);

pub fn backoff(failures: u32) -> Duration {
    Duration::from_secs(match failures {
        0 | 1 => 5,
        2 => 30,
        _ => 120,
    })
}

pub enum Output {
    Line(String),
    Exit(Option<i32>),
}

pub struct Relay {
    /// 감시 프로세스의 pid
    pub pid: u32,
    pub config: Config,
    /// 닫으면 감시 프로세스가 릴레이를 정리하고 끝난다. 트레이가 죽으면 OS가 닫는다.
    leash: Option<ChildStdin>,
    done: Receiver<()>,
}

impl Relay {
    pub fn spawn(config: &Config, on_output: impl Fn(Output) + Clone + Send + 'static) -> Result<Self, String> {
        let dir = config
            .relay_dir
            .as_ref()
            .ok_or(tr!("릴레이 폴더를 먼저 설정하세요.", "Choose a relay folder first."))?;
        if !dir.is_dir() {
            return Err(trf!(
                "릴레이 폴더를 찾을 수 없습니다: {}",
                "Relay folder not found: {}",
                dir.display()
            ));
        }
        let failed = |e: std::io::Error| trf!("claude 실행 실패: {e}", "Could not run claude: {e}");
        let mut cmd = Command::new(crate::config::exe().map_err(failed)?);
        clean_env(&mut cmd);
        os::detach(&mut cmd);
        let mut child = cmd
            .arg("--guard")
            .arg(installed_claude()?)
            .args(args(config))
            .current_dir(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(failed)?;
        let pid = child.id();
        let leash = child.stdin.take();
        for pipe in [
            child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
            child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let send = on_output.clone();
            thread(move || {
                let mut reader = BufReader::with_capacity(1024, pipe);
                let mut buf = Vec::new();
                while reader.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                    let text = strip_ansi(&String::from_utf8_lossy(&buf));
                    let text = text.trim();
                    if !text.is_empty() {
                        send(Output::Line(text.to_owned()));
                    }
                    buf.clear();
                }
            });
        }
        let (tx, done) = channel();
        thread(move || {
            let code = child.wait().ok().and_then(|s| s.code());
            // 감시 프로세스만 강제 종료된 경우에도 릴레이가 남지 않게 한다.
            os::reap();
            let _ = tx.send(());
            // 마지막 오류 줄이 종료 통지보다 먼저 도착하게 한다.
            std::thread::sleep(Duration::from_millis(300));
            on_output(Output::Exit(code));
        });
        Ok(Self {
            pid,
            config: config.clone(),
            leash,
            done,
        })
    }

    /// 정상 종료 요청. 서버 등록을 스스로 해제하고 끝나며, 응답이 없으면 감시 프로세스가 강제로 끝낸다.
    pub fn interrupt(&mut self) {
        self.leash = None;
    }

    /// 로그오프·앱 종료처럼 기다릴 여유가 짧을 때 쓴다. 시간이 넘으면 나머지는 감시 프로세스가 마친다.
    pub fn stop_now(&mut self) {
        self.interrupt();
        let _ = self.done.recv_timeout(Duration::from_secs(4));
    }

    /// 감시 프로세스가 응답하지 않을 때의 마지막 수단
    pub fn kill(&self) {
        os::kill_guard(self.pid);
    }
}

pub fn thread(f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new().stack_size(256 * 1024).spawn(f);
}

fn args(config: &Config) -> Vec<&'static str> {
    let mut args = vec!["remote-control"];
    if !config.precreate_session {
        args.push("--no-create-session-in-dir");
    }
    if let Some(mode) = config.permission_mode.cli() {
        args.extend(["--permission-mode", mode]);
    }
    args
}

pub fn claude_path() -> Option<PathBuf> {
    let native = home().join(".local").join("bin").join(os::CLAUDE_NAMES[0]);
    let path = os::search_path()?;
    std::iter::once(native)
        .chain(std::env::split_paths(&path).flat_map(|d| os::CLAUDE_NAMES.map(|n| d.join(n))))
        .find(|p| p.is_file())
}

/// Claude 세션 안에서 트레이를 켰을 때 하위 세션으로 오인되지 않게 한다.
pub fn clean_env(cmd: &mut Command) {
    cmd.env_remove("CLAUDECODE").env_remove("CLAUDE_CODE_ENTRYPOINT");
    if let Some(path) = os::search_path() {
        cmd.env("PATH", path);
    }
}

fn installed_claude() -> Result<PathBuf, String> {
    claude_path()
        .ok_or_else(|| tr!("Claude Code가 설치되어 있지 않습니다.", "Claude Code is not installed.").to_owned())
}

pub fn claude() -> Result<Command, String> {
    let mut cmd = Command::new(installed_claude()?);
    clean_env(&mut cmd);
    os::hide_console(&mut cmd);
    Ok(cmd)
}

/// `claude --version` → "2.1.358"
pub fn version() -> Option<String> {
    let out = claude().ok()?.arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.split_whitespace()
        .next()
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
        .map(str::to_owned)
}

pub fn update() -> Result<(), String> {
    let out = claude()?
        .arg("update")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let text = [out.stderr, out.stdout].concat();
    let text = strip_ansi(&String::from_utf8_lossy(&text));
    Err(text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or(tr!("알 수 없는 오류", "Unknown error"))
        .to_owned())
}

#[derive(Debug, PartialEq)]
pub enum Info {
    Status(Status),
    Capacity(u32, u32),
    Url(String),
    NotTrusted,
    /// Remote Control 최초 동의 질문. 표준 입력이 없으므로 CLI는 답을 받지 못하고 끝난다.
    NoConsent,
    AlreadyServed,
    /// 로그인 문제를 가리키는 문구. 실제 로그아웃 여부는 `auth`로 확인한다.
    Login,
    /// 화면 안내문처럼 기록할 가치가 없는 줄
    Noise,
    Other,
}

/// CLI 화면 문구에 의존하는 유일한 곳. 모르는 문구는 `Other`로 두어 릴레이는 계속 돈다.
pub fn parse(line: &str) -> Info {
    if line.contains("Workspace not trusted") {
        return Info::NotTrusted;
    }
    if line.contains("Enable Remote Control?") {
        return Info::NoConsent;
    }
    if line.contains("already served by") {
        return Info::AlreadyServed;
    }
    if line.contains("must be logged in") || line.contains("claude auth login") || line.contains("run /login") {
        return Info::Login;
    }
    if let Some(rest) = line.strip_prefix("Capacity: ") {
        let nums = rest.split_whitespace().next().and_then(|t| t.split_once('/'));
        if let Some((Ok(used), Ok(max))) = nums.map(|(a, b)| (a.parse(), b.parse())) {
            return Info::Capacity(used, max);
        }
    }
    if let Some(at) = line.find("https://claude.ai/code") {
        return Info::Url(line[at..].split_whitespace().next().unwrap_or_default().to_owned());
    }
    // "·✔︎· Ready · folder · branch"
    if line.starts_with('·') {
        let word = line
            .split('·')
            .map(str::trim)
            .find(|s| s.starts_with(|c: char| c.is_ascii_uppercase()));
        match word {
            Some("Ready" | "Connected") => return Info::Status(Status::Online),
            Some(w) if w.contains("onnecting") => return Info::Status(Status::Starting),
            _ => {}
        }
    }
    if line.starts_with("Or ask Claude to work") || line.contains("space to show QR") {
        return Info::Noise;
    }
    Info::Other
}

pub fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::PermissionMode;

    /// 2.1.358에서 실제로 받은 출력
    #[test]
    fn parses_real_output() {
        let p = |s: &str| parse(strip_ansi(s).trim());
        assert_eq!(p("·|· Connecting · figgy · HEAD\n"), Info::Status(Status::Starting));
        assert_eq!(
            p("\x1b[1A\x1b[J·✔︎· Ready · figgy · HEAD\n"),
            Info::Status(Status::Online)
        );
        assert_eq!(p("·✔︎· Connected · git"), Info::Status(Status::Online));
        assert_eq!(
            p("    Capacity: 3/32 · New sessions will be created"),
            Info::Capacity(3, 32)
        );
        assert_eq!(
            p("Code anywhere with the Claude mobile app or https://claude.ai/code?environment=env_1\n"),
            Info::Url("https://claude.ai/code?environment=env_1".into())
        );
        assert_eq!(
            p("Error: Workspace not trusted. Please run `claude` in C:\\x"),
            Info::NotTrusted
        );
        assert_eq!(p("Enable Remote Control? (y/n) "), Info::NoConsent);
        assert_eq!(
            p(
                "Remote Control did not start: \"Enable Remote Control?\" got no answer. Run `claude remote-control` at a terminal and answer y once; it won't ask again."
            ),
            Info::NoConsent
        );
        assert_eq!(
            p("Error: This folder is already served by a terminal"),
            Info::AlreadyServed
        );
        assert_eq!(p("Error: You must be logged in to use Remote Control."), Info::Login);
        assert_eq!(p("Session expired. Please run /login to sign in again."), Info::Login);
        assert_eq!(p("space to show QR code · w to toggle spawn mode"), Info::Noise);
        assert_eq!(p("something new"), Info::Other);
    }

    #[test]
    fn builds_args() {
        let mut cfg = Config::default();
        assert_eq!(args(&cfg), ["remote-control", "--no-create-session-in-dir"]);
        cfg.precreate_session = true;
        cfg.permission_mode = PermissionMode::AcceptEdits;
        assert_eq!(args(&cfg), ["remote-control", "--permission-mode", "acceptEdits"]);
    }
}
