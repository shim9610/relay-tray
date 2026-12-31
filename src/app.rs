//! 트레이 앱의 상태와 동작. OS와 무관하며, 이벤트나 예약 시각이 왔을 때만 실행된다.
use crate::auth::{self, Auth};
use crate::config::{self, Config};
use crate::guard;
use crate::i18n::{tr, trf};
use crate::os;
use crate::proto::{Cmd, Snapshot, Status, ToUi};
use crate::relay::{self, Info, Output, Relay, thread};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// 감시 프로세스가 스스로 강제 종료까지 마칠 시간보다 길어야 한다.
const KILL_AFTER: Duration = guard::GRACE.saturating_add(Duration::from_secs(4));
const AUTH_EVERY: Duration = Duration::from_secs(24 * 3600);
const LOG_LINES: usize = 100;

pub enum Event {
    Open,
    Menu(MenuId),
    /// 폴더 승인, Remote Control 동의, 로그인에 쓴 터미널이 닫혔다.
    TerminalClosed,
    Relay(u32, Output),
    Cmd(Cmd),
    UiClosed(u32),
    Version(Option<String>),
    Auth(Option<Auth>),
    Updated(Result<(), String>, Option<String>),
}

/// 어느 스레드에서든 이벤트를 넣고 메인 루프를 깨운다.
#[derive(Clone)]
pub struct Poster {
    tx: Sender<Event>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Poster {
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> (Self, Receiver<Event>) {
        let (tx, rx) = channel();
        (
            Self {
                tx,
                wake: Arc::new(wake),
            },
            rx,
        )
    }

    pub fn post(&self, event: Event) {
        if self.tx.send(event).is_ok() {
            (self.wake)();
        }
    }
}

/// OS별 트레이가 구현하는 부분
pub trait Shell {
    fn show(&mut self, view: &View);
    fn notify(&mut self, title: &str, text: &str);
    fn quit(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum MenuId {
    Open = 1,
    Web,
    Toggle,
    Restart,
    Login,
    Update,
    Quit,
}

pub enum MenuItem {
    Line,
    Label(String),
    Item(MenuId, &'static str, bool),
}

/// 트레이에 보이는 내용. 값이 바뀔 때만 다시 그린다.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub status: Status,
    pub tip: String,
    configured: bool,
    web: bool,
    updating: bool,
}

impl View {
    pub fn menu(&self) -> Vec<MenuItem> {
        use MenuItem::*;
        let s = self.status;
        let mut m = vec![
            Label(self.tip.clone()),
            Line,
            Item(MenuId::Open, tr!("열기", "Open"), true),
            Item(MenuId::Web, tr!("웹에서 열기", "Open in browser"), self.web),
            Line,
        ];
        if s == Status::NeedsLogin {
            m.push(Item(MenuId::Login, tr!("로그인", "Sign in"), true));
        }
        let toggle = if s.active() {
            tr!("중지", "Stop")
        } else {
            tr!("시작", "Start")
        };
        m.extend([
            Item(MenuId::Toggle, toggle, self.configured && s != Status::Stopping),
            Item(MenuId::Restart, tr!("재시작", "Restart"), s == Status::Online),
            Item(
                MenuId::Update,
                if self.updating {
                    tr!("업데이트하는 중", "Updating...")
                } else {
                    tr!("업데이트", "Update")
                },
                !self.updating,
            ),
            Line,
            Item(MenuId::Quit, tr!("종료", "Quit"), true),
        ]);
        m
    }
}

/// 릴레이가 끝난 뒤 할 일
#[derive(Clone, Copy, PartialEq)]
enum After {
    Retry,
    Stop,
    Restart,
    Quit,
}

#[derive(Clone, Copy, PartialEq)]
enum Timer {
    Retry,
    Kill,
    Auth,
}

struct Ui {
    pid: u32,
    tx: Sender<ToUi>,
}

pub struct App<S: Shell> {
    shell: S,
    poster: Poster,
    rx: Receiver<Event>,
    timers: Vec<(Timer, Instant)>,
    shown: Option<View>,
    ui: Option<Ui>,
    relay: Option<Relay>,
    after: After,
    failures: u32,
    online_since: Option<Instant>,
    running_version: Option<String>,
    /// 이번 실행이 사용자의 승인을 요구했다. `NeedsTrust` 또는 `NeedsConsent`
    approval: Option<Status>,
    /// 이번 실행이 로그인 오류를 보고했다.
    login_error: bool,
    last_error: String,
    log: VecDeque<String>,
    snap: Snapshot,
    sent: Option<Snapshot>,
}

impl<S: Shell> App<S> {
    pub fn new(shell: S, poster: Poster, rx: Receiver<Event>, open_ui: bool) -> Self {
        let config = Config::load(&config::path());
        config.language.apply();
        let first_run = config.relay_dir.is_none();
        let mut app = Self {
            shell,
            poster,
            rx,
            timers: Vec::new(),
            shown: None,
            ui: None,
            relay: None,
            after: After::Stop,
            failures: 0,
            online_since: None,
            running_version: None,
            approval: None,
            login_error: false,
            last_error: String::new(),
            log: VecDeque::new(),
            snap: Snapshot {
                config,
                autostart: os::autostart_enabled(),
                ..Default::default()
            },
            sent: None,
        };
        app.query_version();
        app.query_auth();
        if !first_run {
            app.start();
        }
        if first_run || open_ui {
            app.open_ui();
        }
        app.sync();
        app
    }

    /// 쌓인 이벤트와 만료된 예약을 처리하고, 다음에 깨어날 시각을 돌려준다.
    pub fn handle(&mut self) -> Option<Instant> {
        while let Ok(event) = self.rx.try_recv() {
            self.event(event);
        }
        let now = Instant::now();
        while let Some(i) = self.timers.iter().position(|t| t.1 <= now) {
            match self.timers.swap_remove(i).0 {
                Timer::Retry if self.snap.status == Status::Waiting => self.start(),
                Timer::Retry => {}
                Timer::Kill => {
                    if let Some(r) = &self.relay {
                        r.kill();
                    }
                }
                Timer::Auth => self.query_auth(),
            }
        }
        self.sync();
        self.timers.iter().map(|t| t.1).min()
    }

    pub fn view(&self) -> View {
        let s = &self.snap;
        let tip = match s.sessions {
            Some((n, _)) if s.status == Status::Online => {
                trf!("릴레이: 연결됨, 세션 {n}개", "Relay: Connected, sessions: {n}")
            }
            _ => trf!("릴레이: {}", "Relay: {}", s.status.label()),
        };
        View {
            status: s.status,
            tip,
            configured: s.config.relay_dir.is_some(),
            web: s.url.is_some(),
            updating: s.updating,
        }
    }

    pub fn shell(&mut self) -> &mut S {
        &mut self.shell
    }

    /// 트레이를 다시 그려야 할 때(작업 표시줄 재시작 등)
    #[cfg_attr(not(windows), expect(dead_code))]
    pub fn redraw(&mut self) {
        self.shown = None;
        self.sync();
    }

    /// 서버 등록이 남지 않도록 짧게 기다리며 릴레이를 정리한다.
    pub fn shutdown(&mut self) {
        if let Some(mut relay) = self.relay.take() {
            relay.stop_now();
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Open => self.open_ui(),
            Event::Menu(id) => self.menu(id),
            Event::TerminalClosed => {
                if matches!(self.snap.status, Status::NeedsTrust | Status::NeedsConsent) {
                    self.start();
                }
                self.query_auth();
            }
            Event::Relay(pid, out) => {
                if self.relay.as_ref().is_some_and(|r| r.pid == pid) {
                    match out {
                        Output::Line(line) => self.on_line(line),
                        Output::Exit(code) => self.on_exit(code),
                    }
                }
            }
            Event::Cmd(cmd) => self.command(cmd),
            Event::UiClosed(pid) => {
                if self.ui.as_ref().is_some_and(|u| u.pid == pid) {
                    self.ui = None;
                    self.sent = None;
                }
            }
            Event::Version(v) => {
                if self.relay.is_some() && self.running_version.is_none() {
                    self.running_version = v.clone();
                }
                self.snap.version = v;
            }
            Event::Auth(auth) => self.on_auth(auth),
            Event::Updated(result, version) => {
                self.snap.updating = false;
                self.snap.notice = match result {
                    Err(e) => trf!("업데이트 실패: {e}", "Update failed: {e}"),
                    Ok(()) if self.snap.version == version => {
                        tr!("이미 최신 버전입니다.", "Already up to date.").into()
                    }
                    Ok(()) => trf!(
                        "{} 버전으로 업데이트했습니다.",
                        "Updated to version {}.",
                        version.as_deref().unwrap_or("?")
                    ),
                };
                self.write_log(self.snap.notice.clone());
                self.snap.version = version;
            }
        }
    }

    fn menu(&mut self, id: MenuId) {
        let cmd = match id {
            MenuId::Open => return self.open_ui(),
            MenuId::Web => Cmd::OpenWeb,
            MenuId::Toggle if self.snap.status.active() => Cmd::Stop,
            MenuId::Toggle if self.relay.is_some() => Cmd::Restart,
            MenuId::Toggle => Cmd::Start,
            MenuId::Restart => Cmd::Restart,
            MenuId::Login => Cmd::Login,
            MenuId::Update => Cmd::Update,
            MenuId::Quit => Cmd::Quit,
        };
        let stops = matches!(cmd, Cmd::Stop | Cmd::Restart | Cmd::Quit);
        if stops && self.snap.sessions.is_some_and(|s| s.0 > 0) {
            self.open_ui();
            self.sync();
            if let Some(ui) = &self.ui {
                let _ = ui.tx.send(ToUi::Confirm(cmd));
                return;
            }
        }
        self.command(cmd);
    }

    fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Setup { config, autostart } => {
                self.set_config(config);
                self.set_autostart(autostart);
                self.failures = 0;
                self.start();
            }
            Cmd::SetConfig(config) => self.set_config(config),
            Cmd::SetAutostart(on) => self.set_autostart(on),
            Cmd::Start => {
                self.failures = 0;
                self.start();
            }
            Cmd::Stop => self.stop(After::Stop),
            Cmd::Restart => {
                self.failures = 0;
                if self.relay.is_some() {
                    self.stop(After::Restart)
                } else {
                    self.start()
                }
            }
            Cmd::Update => {
                if !self.snap.updating {
                    self.snap.updating = true;
                    self.snap.notice.clear();
                    let poster = self.poster.clone();
                    thread(move || {
                        let result = relay::update();
                        poster.post(Event::Updated(result, relay::version()));
                    });
                }
            }
            Cmd::OpenTrust => {
                if let Some(dir) = self.snap.config.relay_dir.clone() {
                    self.terminal(dir, &[]);
                }
            }
            Cmd::OpenConsent => {
                if let Some(dir) = self.snap.config.relay_dir.clone() {
                    self.terminal(dir, &["remote-control"]);
                }
            }
            Cmd::Login => self.terminal(config::home(), &["auth", "login"]),
            Cmd::OpenWeb => {
                if let Some(url) = self.snap.url.clone().filter(|u| u.starts_with("https://claude.ai/")) {
                    // Windows에서는 내부에서 메시지 루프를 돌 수 있어 별도 스레드에서 부른다.
                    thread(move || os::open_url(&url));
                }
            }
            Cmd::Quit => self.stop(After::Quit),
        }
    }

    /// 사용자가 직접 답해야 하는 절차(폴더 승인, OAuth 로그인)는 CLI를 터미널에서 띄운다.
    fn terminal(&mut self, dir: PathBuf, args: &[&str]) {
        let result = match relay::claude_path() {
            Some(exe) => os::open_terminal(&dir, &exe, args, self.poster.clone()).map_err(|e| e.to_string()),
            None => Err(tr!("Claude Code가 설치되어 있지 않습니다.", "Claude Code is not installed.").into()),
        };
        if let Err(e) = result {
            self.snap.notice = trf!("터미널을 열지 못했습니다: {e}", "Could not open a terminal: {e}");
        }
    }

    fn set_config(&mut self, config: Config) {
        if let Err(e) = config.save(&config::path()) {
            self.snap.notice = trf!("설정을 저장하지 못했습니다: {e}", "Could not save settings: {e}");
        }
        config.language.apply();
        self.snap.config = config;
    }

    fn set_autostart(&mut self, on: bool) {
        if let Err(e) = os::set_autostart(on) {
            self.snap.notice = trf!(
                "시작프로그램 등록을 바꾸지 못했습니다: {e}",
                "Could not change the startup setting: {e}"
            );
        }
        self.snap.autostart = os::autostart_enabled();
    }

    fn arm(&mut self, timer: Timer, after: Duration) {
        self.disarm(timer);
        self.timers.push((timer, Instant::now() + after));
    }

    fn disarm(&mut self, timer: Timer) {
        self.timers.retain(|t| t.0 != timer);
    }

    fn start(&mut self) {
        if self.relay.is_some() {
            return;
        }
        self.disarm(Timer::Retry);
        self.after = After::Retry;
        self.online_since = None;
        self.approval = None;
        self.login_error = false;
        self.last_error.clear();
        self.snap.sessions = None;
        self.snap.url = None;
        self.snap.detail.clear();
        // 출력 스레드는 pid를 알기 전에 시작되므로 나중에 채워 준다.
        let pid = Arc::new(OnceLock::new());
        let (poster, pid2) = (self.poster.clone(), pid.clone());
        match Relay::spawn(&self.snap.config, move |out| {
            poster.post(Event::Relay(*pid2.wait(), out))
        }) {
            Ok(relay) => {
                let _ = pid.set(relay.pid);
                self.relay = Some(relay);
                self.running_version = None;
                self.snap.status = Status::Starting;
                self.write_log(tr!("릴레이를 시작했습니다.", "Relay started.").into());
                self.query_version();
            }
            Err(e) => {
                self.write_log(e.clone());
                self.fail(
                    Status::Failed,
                    tr!("릴레이를 시작하지 못했습니다", "Could not start the relay"),
                    e,
                );
            }
        }
    }

    fn fail(&mut self, status: Status, title: &str, detail: String) {
        self.snap.status = status;
        self.shell.notify(title, &detail);
        self.snap.detail = detail;
    }

    fn stop(&mut self, after: After) {
        self.after = after;
        self.disarm(Timer::Retry);
        let Some(relay) = &mut self.relay else {
            self.snap.status = Status::Stopped;
            self.snap.detail.clear();
            if after == After::Quit {
                self.shell.quit();
            }
            return;
        };
        if self.snap.status == Status::Stopping {
            return;
        }
        self.snap.status = Status::Stopping;
        self.snap.detail.clear();
        relay.interrupt();
        self.arm(Timer::Kill, KILL_AFTER);
    }

    fn on_line(&mut self, line: String) {
        match relay::parse(&line) {
            Info::Status(s) => {
                // 로그인이 끊긴 동안에는 화면 문구보다 확인된 로그인 상태를 우선한다.
                if matches!(self.snap.status, Status::Stopping | Status::NeedsLogin) || self.snap.status == s {
                    return;
                }
                if s == Status::Online {
                    self.online_since.get_or_insert_with(Instant::now);
                }
                self.snap.status = s;
                self.snap.detail.clear();
                self.write_log(trf!("상태: {}", "Status: {}", s.label()));
            }
            Info::Capacity(a, b) => self.snap.sessions = Some((a, b)),
            Info::Url(url) => self.snap.url = Some(url),
            Info::NotTrusted => self.approval = Some(Status::NeedsTrust),
            Info::NoConsent => self.approval = Some(Status::NeedsConsent),
            Info::Login => {
                if !self.login_error {
                    self.login_error = true;
                    self.write_log(line);
                    self.query_auth();
                }
            }
            Info::AlreadyServed => {
                self.last_error = tr!("이 폴더의 릴레이가 이미 실행 중입니다. 터미널에서 켠 릴레이가 있으면 종료하세요. 방금 비정상 종료됐다면 1~2분 뒤 자동으로 연결됩니다.", "A relay is already running for this folder. If you started one in a terminal, stop it. If one just crashed, this connects by itself in a minute or two.").into();
                self.snap.detail = self.last_error.clone();
                self.write_log(line);
            }
            Info::Noise => {}
            Info::Other => {
                if let Some(e) = line.strip_prefix("Error: ") {
                    self.last_error = e.to_owned();
                }
                // 화면을 다시 그리며 반복되는 줄은 한 번만 남긴다.
                if !self.log.iter().rev().take(20).any(|l| l.ends_with(&line)) {
                    self.write_log(line);
                }
            }
        }
    }

    fn on_exit(&mut self, code: Option<i32>) {
        self.disarm(Timer::Kill);
        self.relay = None;
        self.running_version = None;
        self.snap.sessions = None;
        self.snap.url = None;
        self.write_log(trf!(
            "릴레이가 종료됐습니다 (코드 {}).",
            "Relay exited (code {}).",
            code.unwrap_or(-1)
        ));
        match self.after {
            After::Quit => {
                self.snap.status = Status::Stopped;
                self.shell.quit();
            }
            After::Stop => {
                self.snap.status = Status::Stopped;
                self.snap.detail.clear();
            }
            After::Restart => self.start(),
            After::Retry if self.approval == Some(Status::NeedsTrust) => self.fail(
                Status::NeedsTrust,
                tr!("폴더 승인이 필요합니다", "Folder needs your approval"),
                tr!("이 폴더를 처음 사용합니다. 터미널을 열어 신뢰 여부를 승인하세요. 터미널을 닫으면 자동으로 다시 시작합니다.", "Claude Code has not used this folder before. Open the terminal and approve the trust prompt. The relay starts again when you close it.").into(),
            ),
            After::Retry if self.approval == Some(Status::NeedsConsent) => self.fail(
                Status::NeedsConsent,
                tr!("Remote Control 동의가 필요합니다", "Remote Control needs your approval"),
                tr!("이 컴퓨터에서 Remote Control을 처음 사용합니다. 터미널을 열어 y를 입력하고, 연결되면 Ctrl+C로 종료하세요. 터미널이 닫히면 자동으로 다시 시작합니다.", "Remote Control has not been used on this computer before. Open the terminal and answer y, then press Ctrl+C once it connects. The relay starts again when the terminal closes.").into(),
            ),
            After::Retry if self.snap.status == Status::NeedsLogin => {}
            After::Retry => self.retry(),
        }
    }

    fn retry(&mut self) {
        let healthy = self.online_since.is_some_and(|t| t.elapsed() >= relay::HEALTHY);
        self.failures = if healthy { 1 } else { self.failures + 1 };
        // 만료된 로그인이 원인인지 확인한다. 맞다면 결과를 받는 즉시 재시도를 멈춘다.
        self.query_auth();
        if self.failures >= relay::MAX_FAILURES {
            let detail = if self.last_error.is_empty() {
                tr!(
                    "릴레이가 반복해서 종료되어 재시작을 멈췄습니다.",
                    "The relay kept exiting, so restarts were stopped."
                )
                .into()
            } else {
                self.last_error.clone()
            };
            self.fail(
                Status::Failed,
                tr!("릴레이를 유지하지 못했습니다", "Could not keep the relay running"),
                detail,
            );
        } else {
            let wait = relay::backoff(self.failures);
            self.snap.status = Status::Waiting;
            self.snap.detail = trf!(
                "{}초 뒤 다시 시작합니다. {}",
                "Restarting in {} seconds. {}",
                wait.as_secs(),
                self.last_error
            );
            self.arm(Timer::Retry, wait);
        }
    }

    fn on_auth(&mut self, auth: Option<Auth>) {
        self.arm(Timer::Auth, AUTH_EVERY);
        let Some(auth) = auth else { return };
        self.snap.login_days = auth.days_left().filter(|_| auth.logged_in);
        let status = self.snap.status;
        if !auth.logged_in {
            // 사용자가 멈춰 둔 상태라면 방해하지 않는다. 시작할 때 다시 확인된다.
            if !matches!(
                status,
                Status::NeedsLogin | Status::Stopped | Status::Stopping | Status::NeedsTrust | Status::NeedsConsent
            ) {
                self.disarm(Timer::Retry);
                self.write_log(tr!("로그인이 만료됐습니다.", "Sign-in expired.").into());
                self.fail(
                    Status::NeedsLogin,
                    tr!("Claude 로그인이 필요합니다", "Sign in to Claude again"),
                    tr!(
                        "로그인이 만료됐거나 로그아웃됐습니다. 다시 로그인하면 릴레이가 자동으로 이어집니다.",
                        "Your sign-in expired or you signed out. The relay resumes after you sign in again."
                    )
                    .into(),
                );
            }
        } else if status == Status::NeedsLogin {
            self.write_log(tr!("로그인을 확인했습니다.", "Sign-in confirmed.").into());
            self.command(Cmd::Restart);
        } else if let Some(days) = self.snap.login_days.filter(|d| *d <= auth::WARN_DAYS) {
            let text = if days <= 0 {
                tr!(
                    "오늘 만료됩니다. 창에서 미리 다시 로그인할 수 있습니다.",
                    "It expires today. You can sign in again from the window."
                )
                .to_owned()
            } else {
                trf!(
                    "{days}일 뒤 만료됩니다. 창에서 미리 다시 로그인할 수 있습니다.",
                    "Days left: {days}. You can sign in again from the window."
                )
            };
            self.shell.notify(
                tr!("Claude 로그인이 곧 만료됩니다", "Your Claude sign-in expires soon"),
                &text,
            );
        }
    }

    fn query_version(&self) {
        let poster = self.poster.clone();
        thread(move || poster.post(Event::Version(relay::version())));
    }

    fn query_auth(&self) {
        let poster = self.poster.clone();
        thread(move || poster.post(Event::Auth(auth::query())));
    }

    fn pending(&self) -> Vec<String> {
        let Some(relay) = &self.relay else { return Vec::new() };
        let (old, new) = (&relay.config, &self.snap.config);
        let version =
            self.running_version.is_some() && self.snap.version.is_some() && self.running_version != self.snap.version;
        [
            (old.relay_dir != new.relay_dir, tr!("릴레이 폴더", "Relay folder")),
            (
                old.permission_mode != new.permission_mode,
                tr!("권한 모드", "Permission mode"),
            ),
            (
                old.precreate_session != new.precreate_session,
                tr!("세션 미리 만들기", "Start a session in advance"),
            ),
            (version, tr!("새 버전", "New version")),
        ]
        .into_iter()
        .filter(|p| p.0)
        .map(|p| p.1.to_owned())
        .collect()
    }

    /// 바뀐 내용이 있을 때만 트레이와 창을 갱신한다.
    fn sync(&mut self) {
        self.snap.pending = self.pending();
        let view = self.view();
        if self.shown.as_ref() != Some(&view) {
            self.shell.show(&view);
            self.shown = Some(view);
        }
        if let Some(ui) = &self.ui {
            self.snap.log = self.log.iter().cloned().collect();
            if self.sent.as_ref() != Some(&self.snap) {
                let _ = ui.tx.send(ToUi::State(Box::new(self.snap.clone())));
                self.sent = Some(self.snap.clone());
            }
        }
    }

    fn write_log(&mut self, line: String) {
        if self.log.len() == LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(format!("{}  {line}", os::clock()));
    }

    fn open_ui(&mut self) {
        if let Some(ui) = &self.ui {
            os::allow_focus(ui.pid);
            let _ = ui.tx.send(ToUi::Focus);
            return;
        }
        // 밖에서 바뀌었을 수 있는 값을 창을 열 때 다시 읽는다.
        self.snap.autostart = os::autostart_enabled();
        self.query_version();
        self.query_auth();
        let child = config::exe().and_then(|exe| {
            Command::new(exe)
                .arg("--ui")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
        });
        let Ok(mut child) = child else { return };
        let pid = child.id();
        os::allow_focus(pid);
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return;
        };
        let (tx, rx) = channel::<ToUi>();
        thread(move || {
            for msg in rx {
                let Ok(mut line) = serde_json::to_vec(&msg) else {
                    continue;
                };
                line.push(b'\n');
                if stdin.write_all(&line).is_err() {
                    break;
                }
            }
        });
        let poster = self.poster.clone();
        thread(move || {
            for line in BufReader::with_capacity(1024, stdout).lines().map_while(Result::ok) {
                if let Ok(cmd) = serde_json::from_str(&line) {
                    poster.post(Event::Cmd(cmd));
                }
            }
            let _ = child.wait();
            poster.post(Event::UiClosed(pid));
        });
        self.ui = Some(Ui { pid, tx });
        self.sent = None;
    }
}
