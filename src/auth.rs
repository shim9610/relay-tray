//! 로그인 상태 확인. 토큰은 읽지 않고 CLI의 `claude auth status` 결과만 본다.
use crate::relay;
use serde::Deserialize;
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

pub const WARN_DAYS: i64 = 3;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Auth {
    pub logged_in: bool,
    #[serde(default)]
    login_expires_at: Option<serde_json::Value>,
}

impl Auth {
    /// 다시 로그인해야 할 때까지 남은 일수
    pub fn days_left(&self) -> Option<i64> {
        let at = parse_utc(self.login_expires_at.as_ref()?.as_str()?)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        Some((at - now).div_euclid(86_400))
    }
}

/// 확인 자체에 실패하면 None. 이때는 로그아웃으로 단정하지 않는다.
pub fn query() -> Option<Auth> {
    let out = relay::claude()
        .ok()?
        .args(["auth", "status", "--json"])
        .stdin(Stdio::null())
        .output()
        .ok()?;
    // 로그아웃 상태면 종료 코드가 1이지만 JSON은 정상이다.
    serde_json::from_slice(&out.stdout).ok()
}

/// "2027-01-23T04:05:06.789Z" → 유닉스 초
fn parse_utc(s: &str) -> Option<i64> {
    let (date, time) = s.strip_suffix('Z')?.split_once('T')?;
    let mut d = date.split('-').map(|v| v.parse::<i64>().ok());
    let mut t = time.split(['.', ':']).map(|v| v.parse::<i64>().ok());
    let (y, m, d) = (d.next()??, d.next()??, d.next()??);
    let (h, min, sec) = (t.next()??, t.next()??, t.next()??);
    // Howard Hinnant의 days_from_civil
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + h * 3600 + min * 60 + sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_status() {
        assert_eq!(parse_utc("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_utc("2024-02-29T12:00:00Z"), Some(1_709_208_000));
        assert_eq!(parse_utc("내일"), None);
        // 로그아웃 상태에서 실제로 받은 형태
        let a: Auth = serde_json::from_str(r#"{"loggedIn":false,"authMethod":"none","loginExpiresAt":null}"#).unwrap();
        assert!(!a.logged_in && a.days_left().is_none());
        let a: Auth = serde_json::from_str(r#"{"loggedIn":true,"loginExpiresAt":"2020-01-01T00:00:00.000Z"}"#).unwrap();
        assert!(a.days_left().unwrap() < 0);
    }
}
