# Relay Tray

A small tray app that keeps [Claude Code](https://code.claude.com/docs) Remote Control running, so you can reach your machine from claude.ai/code or the Claude mobile app without leaving a terminal open.

> Unofficial. This project is not made, endorsed, or supported by Anthropic.

## Status

| Platform | State |
|---|---|
| Windows 11 | Built and tested |
| macOS, Linux | Built, installed, and run in CI with a stand-in for the `claude` command. Not yet used daily on a real desktop |

The interface is available in English and Korean. It follows the system language, and you can switch in the window.

## Features

- Tray icon showing the relay state, with start, stop, and restart
- Folder picker on first run. You can change the folder later in the settings window
- Permission mode setting. By default the app passes no option, so your existing Claude Code settings apply
- Optional run at startup, switched on or off in the window
- One-click `claude update`
- Sign-in expiry detection, with a reminder in the last 3 days. The relay resumes after you sign in again
- Automatic restart after a crash, waiting 5 seconds, 30 seconds, then 2 minutes. It stops after 5 failures in a row

On Windows 11 the tray process used about 3 MB of private memory and no measurable CPU while idle. While the relay runs, a guard process adds about 2 MB. The settings window is a separate process that uses about 85 MB and exits when you close it. These figures exclude the `claude` processes themselves.

## Requirements

- [Claude Code](https://code.claude.com/docs) installed and signed in with a subscription that includes Remote Control
- Rust 1.95 or later, only to build from source
- On GNOME, an AppIndicator extension, or the tray icon will not appear

## Install

Download the file for your system from [Releases](https://github.com/shim9610/relay-tray/releases). Your settings are kept when you upgrade.

**Windows:** run `relay-tray-<version>-windows-x64-setup.exe`. It installs for the current user without administrator rights and asks whether to run at startup. The installer is not code-signed, so Windows SmartScreen may show a warning.

**macOS 11 or later, Intel and Apple silicon:** open `relay-tray-<version>-macos-universal.dmg` and drag Relay Tray to Applications. The app is not notarized by Apple, so macOS blocks it the first time. Try to open it once, then go to System Settings > Privacy & Security and choose Open Anyway. The app appears in the menu bar, not in the Dock.

**Debian and Ubuntu, 64-bit Intel/AMD, Ubuntu 22.04 or later:**

```
sudo apt install ./relay-tray_<version>_amd64.deb
```

After an upgrade, quit the app and open it again to use the new version. Before removing the package, turn off "Run at startup" in the window.

## Build and run

```
cargo build --release
```

The binary is `target/release/relay-tray` (`relay-tray.exe` on Windows). Start at login is registered with the location of the binary, so turn it off and on again if you move the file.

Each package is built on its own system and needs Python. The Windows installer also needs Inno Setup 6.

| Package | Command |
|---|---|
| Windows installer | `powershell -ExecutionPolicy Bypass -File packaging/build-windows.ps1` |
| macOS dmg | `bash packaging/build-macos.sh` |
| Debian package | `bash packaging/build-linux.sh` |

Only one relay can serve a folder at a time. If `claude remote-control` is already running there in a terminal, stop it first.

## Security

- Remote sessions run on your computer and can read and change files in the relay folder. Pick a folder that contains no passwords or keys.
- The app never reads or stores your credentials. Sign-in is handled by the official `claude auth login` command, and the app only checks the result of `claude auth status`.
- A folder you have not used with Claude Code before must be approved in Claude Code's own trust prompt. The app opens a terminal for this and does not bypass it.
- The first time Remote Control is used on a computer, Claude Code asks whether to enable it. The app opens a terminal for this too and never answers for you.
- The "skip all permission checks" mode requires an extra confirmation.
- The app opens no network ports.

## Configuration

Settings are saved in `~/.relay-tray/config.json`. Set the `RELAY_TRAY_HOME` environment variable to use a different folder.

| Platform | Tray | Start at login |
|---|---|---|
| Windows | Win32 notification area | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` |
| macOS | Menu bar | `~/Library/LaunchAgents/relay-tray.plist` |
| Linux | StatusNotifierItem | `~/.config/autostart/relay-tray.desktop` |

## Known limitations

- Relay state is read from the text the CLI prints. If a Claude Code update changes that text, the displayed state may be wrong while the relay itself keeps running.
- On macOS and Linux, if the tray, its guard, and the backup watcher are all force-killed at the same moment, a relay may be left behind. It is cleaned up the next time the app starts a relay.

## How it works

The resident process owns the tray icon and starts the relay through a small guard process. The guard holds a pipe to the tray, so it notices when the tray quits, crashes, or is force-killed, and then shuts the relay down. If the guard itself is killed, a Windows job object, or a backup watcher on macOS and Linux, ends the relay.

The settings window is the same binary started with `--ui`, and the two exchange JSON over standard input and output.

| Path | Purpose |
|---|---|
| `src/app.rs` | State and behavior shared by all platforms |
| `src/relay.rs` | Runs the CLI and parses its output |
| `src/guard.rs` | Stops the relay when the app goes away |
| `src/auth.rs` | Checks sign-in status |
| `src/os/` | Tray, process control, and start at login for each platform |
| `src/ui.rs` | Settings window |
| `src/i18n.rs` | English and Korean text |
| `tests/orphans.rs` | Kills real processes and checks that no relay is left |
| `tests/app.rs` | Does the same with the whole app on macOS and Linux |
| `packaging/` | Windows, macOS, and Debian packages |

The icon was generated with Higgsfield. Run `python tools/make_assets.py` (requires Pillow) to rebuild the derived files from `assets/source.png`.

## License

[MIT](LICENSE)
