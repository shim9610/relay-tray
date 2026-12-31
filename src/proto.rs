//! 트레이와 UI 프로세스가 표준 입출력으로 주고받는 JSON 한 줄 메시지.
use crate::config::Config;
use crate::i18n::tr;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    #[default]
    Stopped,
    Starting,
    Online,
    Stopping,
    /// 실패 후 자동 재시작을 기다리는 중
    Waiting,
    NeedsTrust,
    /// Remote Control을 처음 쓸 때 CLI가 묻는 동의에 아직 답하지 않았다.
    NeedsConsent,
    NeedsLogin,
    Failed,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stopped => tr!("중지됨", "Stopped"),
            Self::Starting => tr!("연결 중", "Connecting"),
            Self::Online => tr!("연결됨", "Connected"),
            Self::Stopping => tr!("중지하는 중", "Stopping"),
            Self::Waiting => tr!("재시작 대기 중", "Waiting to restart"),
            Self::NeedsTrust => tr!("폴더 승인 필요", "Folder approval needed"),
            Self::NeedsConsent => tr!("Remote Control 동의 필요", "Remote Control approval needed"),
            Self::NeedsLogin => tr!("로그인 필요", "Sign-in needed"),
            Self::Failed => tr!("오류", "Error"),
        }
    }

    pub fn color(self) -> [u8; 3] {
        match self {
            Self::Online => [52, 199, 123],
            Self::Starting | Self::Stopping | Self::Waiting => [245, 176, 65],
            Self::NeedsTrust | Self::NeedsConsent | Self::NeedsLogin | Self::Failed => [235, 87, 87],
            Self::Stopped => [140, 145, 158],
        }
    }

    /// 릴레이 프로세스가 살아 있거나 곧 다시 뜨는 상태인가
    pub fn active(self) -> bool {
        matches!(self, Self::Starting | Self::Online | Self::Stopping | Self::Waiting)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub config: Config,
    pub autostart: bool,
    pub status: Status,
    pub detail: String,
    pub sessions: Option<(u32, u32)>,
    pub url: Option<String>,
    pub version: Option<String>,
    /// 다시 로그인해야 할 때까지 남은 일수
    pub login_days: Option<i64>,
    pub updating: bool,
    pub notice: String,
    /// 재시작해야 적용되는 항목
    pub pending: Vec<String>,
    pub log: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum ToUi {
    State(Box<Snapshot>),
    Focus,
    /// 열린 세션이 끊기는 명령을 창에서 확인받는다.
    Confirm(Cmd),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Cmd {
    Setup { config: Config, autostart: bool },
    SetConfig(Config),
    SetAutostart(bool),
    Start,
    Stop,
    Restart,
    Update,
    OpenTrust,
    OpenConsent,
    Login,
    OpenWeb,
    Quit,
}
