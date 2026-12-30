"""배포 파일에 넣을 의존성 라이선스 고지문을 만든다: python tools/third_party.py <대상> <출력 파일>"""
import json
import subprocess
import sys
from collections import defaultdict
from pathlib import Path

target, output = sys.argv[1:3]
meta = json.loads(
    subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", target],
        check=True,
        capture_output=True,
    ).stdout
)
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
root = meta["resolve"]["root"]

# 실행 파일에 들어가는 의존성만 따라간다. 빌드·테스트 전용은 뺀다.
seen, todo = set(), [root]
while todo:
    node = todo.pop()
    if node in seen:
        continue
    seen.add(node)
    todo += [d["pkg"] for d in nodes[node]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
seen.discard(root)

texts, missing = defaultdict(list), []
for p in sorted((packages[i] for i in seen), key=lambda p: (p["name"], p["version"])):
    label = f"{p['name']} {p['version']} ({p['license']})"
    folder = Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.upper().startswith(("LICEN", "COPYING", "NOTICE", "UNLICENSE"))]
    if not files:
        missing.append(f"{label} {p['repository'] or ''}")
    for f in files:
        texts[f.read_text("utf-8", "replace").replace("\r\n", "\n").strip()].append(label)

line = "=" * 78
parts = ["Relay Tray includes the following third-party software.\n"]
for text, users in sorted(texts.items(), key=lambda t: t[1][0]):
    parts.append(f"{line}\n" + "\n".join(users) + f"\n{line}\n\n{text}\n")
if missing:
    parts.append(f"{line}\nLicense named in the package, no license file included\n{line}\n\n" + "\n".join(missing) + "\n")
Path(output).write_text("\n".join(parts), "utf-8")
print(f"{len(seen)} packages, {len(missing)} without a license file")
