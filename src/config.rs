use crate::i18n::{Language, tr};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PermissionMode {
    /// 옵션을 넘기지 않고 Claude 설정을 그대로 따른다.
    #[default]
    Inherit,
    /// CLI의 `default` 모드.
    Default,
    AcceptEdits,
    Plan,
    Auto,
    DontAsk,
    BypassPermissions,
}

impl PermissionMode {
    pub const ALL: [Self; 7] = [
        Self::Inherit,
        Self::Default,
        Self::AcceptEdits,
        Self::Plan,
        Self::Auto,
        Self::DontAsk,
        Self::BypassPermissions,
    ];

    pub fn cli(self) -> Option<&'static str> {
        Some(match self {
            Self::Inherit => return None,
            Self::Default => "default",
            Self::AcceptEdits => "acceptEdits",
            Self::Plan => "plan",
            Self::Auto => "auto",
            Self::DontAsk => "dontAsk",
            Self::BypassPermissions => "bypassPermissions",
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Inherit => tr!("기본값 (Claude 설정 따름)", "Default (use Claude settings)"),
            Self::Default => tr!("매번 확인", "Ask every time"),
            Self::AcceptEdits => tr!("파일 편집 자동 승인", "Accept file edits"),
            Self::Plan => tr!("계획 모드", "Plan mode"),
            Self::Auto => tr!("자동 모드", "Auto mode"),
            Self::DontAsk => tr!("묻지 않고 거부", "Deny without asking"),
            Self::BypassPermissions => tr!("모든 권한 확인 생략", "Skip all permission checks"),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// None이면 첫 실행 설정을 아직 마치지 않은 상태다.
    pub relay_dir: Option<PathBuf>,
    pub permission_mode: PermissionMode,
    pub precreate_session: bool,
    pub language: Language,
}

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_default()
}

/// 이 앱의 실행 파일. Linux에서는 실행 중에 패키지가 업그레이드되면 경로 끝에 " (deleted)"가 붙으므로 뗀다.
pub fn exe() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let replaced = exe
        .to_str()
        .and_then(|p| p.strip_suffix(" (deleted)"))
        .map(PathBuf::from);
    Ok(replaced.filter(|p| p.is_file()).unwrap_or(exe))
}

/// 설정 폴더. 테스트할 때는 RELAY_TRAY_HOME으로 바꿀 수 있다.
pub fn dir() -> PathBuf {
    std::env::var_os("RELAY_TRAY_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".relay-tray"))
}

pub fn path() -> PathBuf {
    dir().join("config.json")
}

impl Config {
    /// 파일이 없으면 기본값. 손상된 파일은 `.bad`로 남겨 두고 다시 설정받는다.
    pub fn load(path: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            let _ = std::fs::rename(path, path.with_extension("json.bad"));
            Self::default()
        })
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // 저장 도중 전원이 꺼져도 기존 설정이 남도록 임시 파일을 거친다.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_recovers() {
        let dir = std::env::temp_dir().join(format!("relay-tray-test-{}", std::process::id()));
        let file = dir.join("config.json");
        assert_eq!(Config::load(&file), Config::default());
        let cfg = Config {
            relay_dir: Some("C:\\작업 폴더".into()),
            permission_mode: PermissionMode::Plan,
            precreate_session: true,
            language: Language::English,
        };
        cfg.save(&file).unwrap();
        cfg.save(&file).unwrap();
        assert_eq!(Config::load(&file), cfg);
        std::fs::write(&file, "{깨짐").unwrap();
        assert_eq!(Config::load(&file), Config::default());
        assert!(dir.join("config.json.bad").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn missing_fields_use_defaults() {
        let cfg: Config = serde_json::from_str(r#"{"relay_dir":"C:\\git"}"#).unwrap();
        assert_eq!(cfg.permission_mode, PermissionMode::Inherit);
        assert_eq!(cfg.permission_mode.cli(), None);
    }
}
