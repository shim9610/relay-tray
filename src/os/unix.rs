//! macOS와 Linux가 함께 쓰는 부분
use crate::app::{Event, Poster};
use crate::config;
use crate::relay::thread;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, IntoRawFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

pub const CLAUDE_NAMES: [&str; 1] = ["claude"];

pub fn hide_console(_: &mut Command) {}

pub fn allow_focus(_: u32) {}

/// 감시 프로세스를 새 세션으로 분리해 터미널의 Ctrl+C나 닫힘에 함께 죽지 않게 한다.
pub fn detach(cmd: &mut Command) {
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

pub fn kill_guard(pid: u32) {
    reap();
    unsafe { libc::kill(pid as libc::pid_t, libc::SIGKILL) };
}

static WAKE: AtomicI32 = AtomicI32::new(-1);

extern "C" fn wake(_: libc::c_int) {
    // 신호 처리기 안에서는 write처럼 안전한 호출만 할 수 있다.
    unsafe { libc::write(WAKE.load(Ordering::Relaxed), [1u8].as_ptr().cast(), 1) };
}

/// 감시 프로세스에 온 종료 신호도 정리 요청으로 처리한다. 처리기는 exec 때 초기화되어 릴레이에 물려지지 않는다.
pub fn on_terminate(f: impl Fn() + Send + 'static) {
    let Ok((mut rx, tx)) = io::pipe() else { return };
    WAKE.store(tx.into_raw_fd(), Ordering::Relaxed);
    let handler: extern "C" fn(libc::c_int) = wake;
    for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
        unsafe { libc::signal(signal, handler as *const () as libc::sighandler_t) };
    }
    std::thread::spawn(move || {
        while rx.read_exact(&mut [0]).is_ok() {
            f();
        }
    });
}

fn pid_file() -> PathBuf {
    config::dir().join("relay.pid")
}

struct Process {
    pid: libc::pid_t,
    parent: libc::pid_t,
    group: libc::pid_t,
}

fn processes() -> Vec<Process> {
    let out = Command::new("ps").args(["-A", "-o", "pid=,ppid=,pgid="]).output();
    let text = out
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut n = line.split_whitespace().map(|v| v.parse().ok());
            Some(Process {
                pid: n.next()??,
                parent: n.next()??,
                group: n.next()??,
            })
        })
        .collect()
}

/// `roots`와 그 하위 프로세스 전부
fn descendants(mut tree: Vec<libc::pid_t>, all: &[Process]) -> Vec<libc::pid_t> {
    let mut i = 0;
    while i < tree.len() {
        let children = all
            .iter()
            .filter(|p| p.parent == tree[i] && !tree.contains(&p.pid))
            .map(|p| p.pid);
        let children: Vec<_> = children.collect();
        tree.extend(children);
        i += 1;
    }
    tree
}

/// 기록된 릴레이 그룹에서 아직 살아 있는 프로세스. 번호가 다른 프로그램에 재사용된 경우를
/// 가려내려고 감시 프로세스의 세션 번호까지 맞는지 본다.
fn recorded(all: &[Process]) -> Vec<libc::pid_t> {
    let text = std::fs::read_to_string(pid_file()).unwrap_or_default();
    let mut n = text
        .split_whitespace()
        .map(|v| v.parse::<libc::pid_t>().ok().filter(|v| *v > 1));
    let (Some(Some(group)), Some(Some(session))) = (n.next(), n.next()) else {
        return Vec::new();
    };
    let ours = |p: &&Process| p.group == group && unsafe { libc::getsid(p.pid) } == session;
    all.iter().filter(ours).map(|p| p.pid).collect()
}

fn kill_all(pids: &[libc::pid_t]) {
    for pid in pids {
        unsafe { libc::kill(*pid, libc::SIGKILL) };
    }
}

/// 감시 프로세스가 강제 종료돼 남은 릴레이를 끝낸다.
pub fn reap() {
    let all = processes();
    kill_all(&descendants(recorded(&all), &all));
}

/// 감시 프로세스가 강제 종료되면 대신 정리하는 보조 감시. 이름이 달라 `killall relay-tray`에 함께 죽지 않는다.
const SENTINEL: &str = r#"
trap '' INT TERM HUP
read -r _
kill -s INT -- "-$1" 2>/dev/null || exit 0
i=0
while [ "$i" -lt 8 ]; do
  sleep 1
  kill -s 0 -- "-$1" 2>/dev/null || exit 0
  i=$((i + 1))
done
kill -s KILL -- "-$1" 2>/dev/null
"#;

pub struct Tree(Vec<libc::pid_t>);

pub struct Leash {
    sentinel: Option<Child>,
}

impl Leash {
    pub fn new(cmd: &mut Command) -> io::Result<Self> {
        // 직전 릴레이가 아직 정상 종료를 진행 중이면 기다려 준다.
        for _ in 0..90 {
            if recorded(&processes()).is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        reap();

        std::fs::create_dir_all(config::dir())?;
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(pid_file())?;
        #[cfg(target_os = "linux")]
        let parent = std::process::id() as libc::pid_t;
        cmd.process_group(0);
        unsafe {
            cmd.pre_exec(move || {
                #[cfg(target_os = "linux")]
                {
                    // 감시 프로세스가 강제 종료되면 커널이 릴레이에 정상 종료 신호를 보낸다.
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGINT);
                    // 그 전에 이미 죽었다면 시작하지 않는다.
                    if libc::getppid() != parent {
                        libc::_exit(1);
                    }
                }
                // 릴레이가 시작되기 전에 번호를 적어, 기록 없이 떠 있는 순간을 없앤다.
                write_number(file.as_raw_fd(), libc::getpid())?;
                write_number(file.as_raw_fd(), libc::getsid(0))
            });
        }
        Ok(Self { sentinel: None })
    }

    pub fn started(&mut self, pid: u32) {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", SENTINEL, "relay-sentinel", &pid.to_string()]);
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
        detach(&mut cmd);
        self.sentinel = cmd.spawn().ok();
    }

    /// Ctrl+C와 같은 신호를 보내고, 나중에 확인할 하위 프로세스 목록을 돌려준다.
    pub fn interrupt(&self, pid: u32) -> Tree {
        let pid = pid as libc::pid_t;
        let tree = descendants(vec![pid], &processes());
        unsafe { libc::killpg(pid, libc::SIGINT) };
        Tree(tree)
    }

    /// 다른 프로세스 그룹으로 옮겨 간 하위 프로세스까지 끝낸다.
    pub fn kill(&self, tree: Tree) {
        kill_all(&tree.0);
    }

    pub fn sweep(&mut self, pid: u32) {
        unsafe { libc::killpg(pid as libc::pid_t, libc::SIGKILL) };
        if let Some(mut sentinel) = self.sentinel.take() {
            let _ = sentinel.kill();
            let _ = sentinel.wait();
        }
    }
}

/// fork와 exec 사이에서도 안전하도록 메모리 할당 없이 숫자를 적는다.
fn write_number(fd: RawFd, mut n: libc::pid_t) -> io::Result<()> {
    let mut text = [b' '; 12];
    let mut at = text.len() - 1;
    while n > 0 {
        at -= 1;
        text[at] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    let text = &text[at..];
    match unsafe { libc::write(fd, text.as_ptr().cast(), text.len()) } {
        n if n == text.len() as isize => Ok(()),
        _ => Err(io::Error::last_os_error()),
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
    use super::*;

    #[test]
    fn finds_descendants() {
        let p = |pid, parent| Process { pid, parent, group: 0 };
        let all = [p(10, 1), p(11, 10), p(12, 11), p(20, 1)];
        assert_eq!(descendants(vec![10], &all), [10, 11, 12]);
        assert!(descendants(Vec::new(), &all).is_empty());
    }

    #[test]
    fn quotes_shell_text() {
        assert_eq!(quote("/a b/it's"), r"'/a b/it'\''s'");
    }
}
