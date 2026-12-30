#!/bin/bash
# 설치한 앱을 가짜 claude와 함께 켜서 릴레이와 창이 뜨는지 보고, 끈 뒤 남는 것이 없는지 확인한다.
# 사용법: smoke.sh <실행 파일> <화면 저장 경로>
set -euo pipefail
bin=$1 shot=$2
HOME=$(mktemp -d)
export HOME
mkdir -p "$HOME/.local/bin" "$HOME/.relay-tray"
echo "{\"relay_dir\":\"$HOME\",\"language\":\"korean\"}" > "$HOME/.relay-tray/config.json"
cat > "$HOME/.local/bin/claude" <<'CLAUDE'
#!/bin/sh
case "$*" in
  *remote-control*)
    trap 'exit 0' INT
    echo $$ > "$HOME/pid"
    echo "·✔︎· Ready · test · main"
    while :; do sleep 1; done ;;
  *auth*) echo '{"loggedIn":true}' ;;
  *) echo "2.1.0 (Claude Code)" ;;
esac
CLAUDE
chmod +x "$HOME/.local/bin/claude"

"$bin" &
tray=$!
for _ in $(seq 60); do [ -s "$HOME/pid" ] && break; sleep 0.5; done
relay=$(cat "$HOME/pid")
sleep 6
kill -0 "$tray" "$relay"
ui=$(pgrep -P "$tray" -f -- --ui) || { echo "설정 창이 떠 있지 않다"; exit 1; }
if command -v screencapture >/dev/null; then screencapture -x "$shot" || true; else import -window root "$shot" || true; fi

kill -TERM "$tray"
for _ in $(seq 30); do kill -0 "$relay" 2>/dev/null || break; sleep 0.5; done
if kill -0 "$relay" 2>/dev/null; then echo "릴레이가 남았다"; exit 1; fi
sleep 1
if kill -0 "$ui" 2>/dev/null; then echo "설정 창이 남았다"; exit 1; fi
echo "통과"
