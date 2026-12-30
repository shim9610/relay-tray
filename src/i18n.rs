//! 화면 문구의 언어. `tr!`은 고정 문구, `trf!`는 값이 들어가는 문구에 쓴다.
use crate::os;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Language {
    #[default]
    System,
    Korean,
    English,
}

impl Language {
    pub const ALL: [Self; 3] = [Self::System, Self::Korean, Self::English];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => tr!("시스템 설정 따름", "Use system language"),
            Self::Korean => "한국어",
            Self::English => "English",
        }
    }

    pub fn apply(self) {
        static SYSTEM: OnceLock<bool> = OnceLock::new();
        let korean = match self {
            Self::System => *SYSTEM.get_or_init(os::system_is_korean),
            Self::Korean => true,
            Self::English => false,
        };
        KOREAN.store(korean, Ordering::Relaxed);
    }
}

static KOREAN: AtomicBool = AtomicBool::new(false);

pub fn korean() -> bool {
    KOREAN.load(Ordering::Relaxed)
}

macro_rules! tr {
    ($ko:expr, $en:expr $(,)?) => {
        if $crate::i18n::korean() { $ko } else { $en }
    };
}

macro_rules! trf {
    ($ko:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::korean() { format!($ko $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}

pub(crate) use {tr, trf};
