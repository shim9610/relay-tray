# Claude Tray

`claude remote-control`을 트레이에서 실행하고 관리하는 앱입니다. Claude Code가 설치되어 있어야 합니다.

## 기능

- 트레이 아이콘으로 상태 표시, 시작, 중지, 재시작
- 첫 실행 때 릴레이 폴더 선택, 이후 창에서 변경
- 권한 모드 설정. 기본값은 옵션을 넘기지 않고 Claude 설정을 따릅니다.
- 컴퓨터 로그인 시 자동 실행
- Claude Code 업데이트
- 로그인 만료 감지, 만료 3일 전 알림, 재로그인 후 릴레이 자동 재개
- 비정상 종료 시 재시작. 5초, 30초, 2분 간격으로 시도하고 5회 연속 실패하면 멈춥니다.

로그인은 공식 명령 `claude auth login`이 처리합니다. 이 앱은 토큰을 읽거나 저장하지 않습니다.

## 빌드

```
cargo build --release
```

결과물은 `target/release/claude-tray`입니다. 자동 실행은 켤 때의 실행 파일 위치로 등록되므로, 파일을 옮겼다면 자동 실행을 다시 켜야 합니다.

## 설정

`~/.claude-tray/config.json`에 저장됩니다. `CLAUDE_TRAY_HOME` 환경 변수로 폴더를 바꿀 수 있습니다.

## OS별 참고

| OS | 트레이 | 자동 실행 |
|---|---|---|
| Windows | Win32 | `HKCU\...\Run` |
| macOS | 메뉴 막대 | `~/Library/LaunchAgents/claude-tray.plist` |
| Linux | StatusNotifierItem | `~/.config/autostart/claude-tray.desktop` |

- GNOME에서는 AppIndicator 확장이 있어야 트레이 아이콘이 보입니다.
- macOS에서는 앱이 강제 종료되면 릴레이가 남을 수 있습니다. Windows와 Linux에서는 함께 종료됩니다.

## 구조

상주 프로세스는 트레이만 담당합니다. 창은 `--ui`로 띄운 별도 프로세스이며 닫으면 종료됩니다. 두 프로세스는 표준 입출력으로 JSON을 주고받습니다.

- `src/app.rs`: 상태와 동작 (OS 공통)
- `src/relay.rs`: CLI 실행과 출력 해석. CLI 문구가 바뀌면 `parse`를 고칩니다.
- `src/auth.rs`: 로그인 상태 확인
- `src/os/`: OS별 트레이, 프로세스, 자동 실행
- `src/ui.rs`: 창

아이콘 원본은 `assets/source.png`(Higgsfield로 생성)이고, `python tools/make_assets.py`로 나머지를 만듭니다.
