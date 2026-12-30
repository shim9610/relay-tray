# Relay Tray

A small tray app that keeps [Claude Code](https://code.claude.com/docs) Remote Control running, so you can reach your machine from claude.ai/code or the Claude mobile app without leaving a terminal open.

> Unofficial. This project is not made, endorsed, or supported by Anthropic.

## Status

| Platform | State |
|---|---|
| Windows 11 | Built and tested |
| macOS, Linux | Compile checks only. Not yet run on a real machine |

The interface is available in English and Korean. It follows the system language, and you can switch in the window.

## Features

- Tray icon showing the relay state, with start, stop, and restart
- Folder picker on first run. You can change the folder later in the settings window
- Permission mode setting. By default the app passes no option, so your existing Claude Code settings apply
- Optional run at startup, switched on or off in the window
- One-click `claude update`
- Sign-in expiry detection, with a reminder in the last 3 days. The relay resumes after you sign in again
- Automatic restart after a crash, waiting 5 seconds, 30 seconds, then 2 minutes. It stops after 5 failures in a row

On Windows 11 the tray process used about 3 MB of private memory and no measurable CPU while idle. The settings window is a separate process that uses about 85 MB and exits when you close it. These figures exclude the `claude` processes themselves.

## Requirements

- [Claude Code](https://code.claude.com/docs) installed and signed in with a subscription that includes Remote Control
- Rust 1.95 or later, to build from source
- On GNOME, an AppIndicator extension, or the tray icon will not appear

## Build and run

```
cargo build --release
```

The binary is `target/release/relay-tray` (`relay-tray.exe` on Windows). Start at login is registered with the location of the binary, so turn it off and on again if you move the file.

Only one relay can serve a folder at a time. If `claude remote-control` is already running there in a terminal, stop it first.

## Security

- Remote sessions run on your computer and can read and change files in the relay folder. Pick a folder that contains no passwords or keys.
- The app never reads or stores your credentials. Sign-in is handled by the official `claude auth login` command, and the app only checks the result of `claude auth status`.
- A folder you have not used with Claude Code before must be approved in Claude Code's own trust prompt. The app opens a terminal for this and does not bypass it.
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
- On macOS, the relay can keep running if the tray app is force-quit. On Windows and Linux it is stopped too.

## How it works

The resident process owns the tray icon and the relay. The settings window is the same binary started with `--ui`, and the two exchange JSON over standard input and output.

| Path | Purpose |
|---|---|
| `src/app.rs` | State and behavior shared by all platforms |
| `src/relay.rs` | Runs the CLI and parses its output |
| `src/auth.rs` | Checks sign-in status |
| `src/os/` | Tray, process control, and start at login for each platform |
| `src/ui.rs` | Settings window |
| `src/i18n.rs` | English and Korean text |

The icon was generated with Higgsfield. Run `python tools/make_assets.py` (requires Pillow) to rebuild the derived files from `assets/source.png`.

## License

[MIT](LICENSE)
