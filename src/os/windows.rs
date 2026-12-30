use crate::app::{App, Event, MenuId, MenuItem, Poster, Shell, View};
use crate::icon;
use crate::proto::{Cmd, Status};
use crate::relay::{clean_env, thread};
use std::cell::RefCell;
use std::ffi::OsString;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::ptr::{null, null_mut};
use std::time::Instant;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Console::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const CLAUDE_NAMES: [&str; 2] = ["claude.exe", "claude.cmd"];

pub fn search_path() -> Option<OsString> {
    std::env::var_os("PATH")
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn hide_console(cmd: &mut Command) {
    cmd.creation_flags(CREATE_NO_WINDOW);
}

pub fn detach(_: &mut Command) {}

/// 작업 개체가 모두 처리하므로 남는 릴레이가 없다.
pub fn reap() {}

pub fn on_terminate(_: impl Fn() + Send + 'static) {}

pub fn kill_guard(pid: u32) {
    unsafe {
        let process = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !process.is_null() {
            TerminateProcess(process, 1);
            CloseHandle(process);
        }
    }
}

/// 감시 프로세스가 자신을 작업 개체에 넣은 뒤 릴레이를 띄운다. 자식은 처음부터 작업에 속하므로
/// 보호받지 못하는 순간이 없고, 감시 프로세스가 어떻게 끝나든 핸들이 닫히며 모두 종료된다.
pub struct Leash;

pub struct Tree;

impl Leash {
    pub fn new(cmd: &mut Command) -> io::Result<Self> {
        // Ctrl+C 무시 설정을 물려받았으면 릴레이도 정상 종료 신호를 무시하게 되므로 푼다.
        unsafe { SetConsoleCtrlHandler(None, 0) };
        hide_console(cmd);
        unsafe {
            // 핸들은 일부러 닫지 않는다. 닫는 순간 이 프로세스도 종료된다.
            let job = CreateJobObjectW(null(), null());
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = size_of_val(&info) as u32;
            if SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const info).cast(), size) == 0
                || AssignProcessToJobObject(job, GetCurrentProcess()) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Self)
    }

    pub fn started(&mut self, _: u32) {}

    /// 릴레이의 숨은 콘솔에 Ctrl+C를 보낸다. 같은 신호가 자신에게도 오므로 먼저 무시해 둔다.
    pub fn interrupt(&self, pid: u32) -> Tree {
        unsafe {
            FreeConsole();
            // 막 시작한 프로세스는 콘솔이 아직 없을 수 있다.
            for _ in 0..20 {
                if AttachConsole(pid) != 0 {
                    SetConsoleCtrlHandler(None, 1);
                    GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        Tree
    }

    /// 감시 프로세스가 끝날 때 작업 개체가 나머지를 종료한다.
    pub fn kill(&self, _: Tree) {}

    pub fn sweep(&mut self, _: u32) {}
}

pub fn clock() -> String {
    unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond)
    }
}

pub fn system_is_korean() -> bool {
    const LANG_KOREAN: u16 = 0x12;
    unsafe { GetUserDefaultUILanguage() & 0x3ff == LANG_KOREAN }
}

pub fn open_url(url: &str) {
    unsafe { ShellExecuteW(null_mut(), null(), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

pub fn allow_focus(pid: u32) {
    unsafe { AllowSetForegroundWindow(pid) };
}

pub fn open_terminal(dir: &Path, exe: &Path, args: &[&str], poster: Poster) -> io::Result<()> {
    let mut cmd = Command::new("cmd.exe");
    clean_env(&mut cmd);
    // 실패하면 오류를 읽을 수 있게 창을 남긴다.
    cmd.raw_arg(format!(
        "/d /s /c \"\"{}\" {} || pause\"",
        exe.display(),
        args.join(" ")
    ));
    let mut child = cmd.current_dir(dir).creation_flags(CREATE_NEW_CONSOLE).spawn()?;
    thread(move || {
        let _ = child.wait();
        poster.post(Event::TerminalClosed);
    });
    Ok(())
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// 작업 관리자의 시작 앱 사용/사용 안 함 상태가 저장되는 곳
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const NAME: &str = "RelayTray";

fn autostart_command() -> io::Result<String> {
    Ok(format!("\"{}\" --autostart", std::env::current_exe()?.display()))
}

fn read_value(key: &str, flags: u32) -> Option<Vec<u8>> {
    let mut buf = vec![0u8; 2048];
    let mut len = buf.len() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(NAME).as_ptr(),
            flags,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    buf.truncate(len as usize);
    (r == ERROR_SUCCESS).then_some(buf)
}

pub fn autostart_enabled() -> bool {
    let Ok(command) = autostart_command() else { return false };
    let want: Vec<u8> = wide(&command).into_iter().flat_map(u16::to_le_bytes).collect();
    // 작업 관리자에서 끄면 첫 바이트가 홀수가 된다.
    let disabled = read_value(APPROVED, RRF_RT_REG_BINARY).is_some_and(|v| v.first().is_some_and(|b| b & 1 == 1));
    !disabled && read_value(RUN, RRF_RT_REG_SZ).is_some_and(|v| v == want)
}

pub fn set_autostart(on: bool) -> io::Result<()> {
    let (run, approved, name) = (wide(RUN), wide(APPROVED), wide(NAME));
    let r = unsafe {
        if on {
            let v = wide(&autostart_command()?);
            RegDeleteKeyValueW(HKEY_CURRENT_USER, approved.as_ptr(), name.as_ptr());
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                run.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                v.as_ptr().cast(),
                (v.len() * 2) as u32,
            )
        } else {
            match RegDeleteKeyValueW(HKEY_CURRENT_USER, run.as_ptr(), name.as_ptr()) {
                ERROR_FILE_NOT_FOUND => ERROR_SUCCESS,
                r => r,
            }
        }
    };
    if r == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(r as i32))
    }
}

/// 설정 폴더를 따로 지정한 실행은 평소 쓰는 앱과 별개로 취급한다.
fn instance_name(base: &str) -> Vec<u16> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    match std::env::var_os("RELAY_TRAY_HOME") {
        None => wide(base),
        Some(home) => {
            let mut hash = DefaultHasher::new();
            home.hash(&mut hash);
            wide(&format!("{base}-{:x}", hash.finish()))
        }
    }
}

fn running_window() -> Option<(HWND, u32)> {
    unsafe {
        let hwnd = FindWindowW(instance_name(CLASS).as_ptr(), null());
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        (!hwnd.is_null()).then_some((hwnd, pid))
    }
}

/// 실행 중인 앱에 종료를 요청하고 끝날 때까지 기다린다. 실행 중이 아니면 바로 성공한다.
pub fn quit_running() -> bool {
    let Some((hwnd, pid)) = running_window() else {
        return true;
    };
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if process.is_null() {
            return false;
        }
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
        let done = WaitForSingleObject(process, 15_000) == WAIT_OBJECT_0;
        CloseHandle(process);
        done
    }
}

const CLASS: &str = "RelayTrayWindow";
const WM_TRAY: u32 = WM_APP + 1;
const WM_EVENT: u32 = WM_APP + 2;
const WM_OPEN: u32 = WM_APP + 3;
const WM_QUIT_NOW: u32 = WM_APP + 4;

struct Tray {
    hwnd: HWND,
    icon: HICON,
    status: Option<Status>,
}

thread_local! {
    static APP: RefCell<Option<(App<Tray>, Poster)>> = const { RefCell::new(None) };
}

/// 메뉴처럼 내부 메시지 루프를 도는 호출은 이 안에서 하지 않는다.
fn with<R>(f: impl FnOnce(&mut App<Tray>, &Poster) -> R) -> Option<R> {
    APP.with(|a| a.try_borrow_mut().ok()?.as_mut().map(|(app, poster)| f(app, poster)))
}

pub fn run(open_ui: bool) {
    let class = instance_name(CLASS);
    unsafe {
        let mutex = CreateMutexW(null(), 0, instance_name("Local\\RelayTray").as_ptr());
        if !mutex.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            if open_ui && let Some((other, pid)) = running_window() {
                AllowSetForegroundWindow(pid);
                PostMessageW(other, WM_OPEN, 0, 0);
            }
            return;
        }
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        // TaskbarCreated 같은 방송 메시지를 받아야 하므로 메시지 전용 창을 쓰지 않는다.
        let title = wide("Relay Tray");
        let (parent, menu) = (null_mut(), null_mut());
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            parent,
            menu,
            instance,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        let target = hwnd as usize;
        let (poster, rx) = Poster::new(move || {
            PostMessageW(target as HWND, WM_EVENT, 0, 0);
        });
        let tray = Tray {
            hwnd,
            icon: null_mut(),
            status: None,
        };
        let app = App::new(tray, poster.clone(), rx, open_ui);
        APP.with(|a| *a.borrow_mut() = Some((app, poster)));
        pump(hwnd);

        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
        APP.with(|a| a.borrow_mut().take());
    }
}

fn pump(hwnd: HWND) {
    let Some(next) = with(|a, _| a.handle()) else { return };
    unsafe {
        match next {
            Some(at) => {
                let ms = at.saturating_duration_since(Instant::now()).as_millis() as u32;
                SetTimer(hwnd, 1, ms.saturating_add(10), None);
            }
            None => {
                KillTimer(hwnd, 1);
            }
        }
    }
}

fn post(hwnd: HWND, event: Event) {
    with(|_, p| p.post(event));
    pump(hwnd);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    thread_local!(static TASKBAR_CREATED: u32 = unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) });
    match msg {
        WM_EVENT | WM_TIMER => pump(hwnd),
        WM_OPEN => post(hwnd, Event::Open),
        WM_TRAY => match l as u32 {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => post(hwnd, Event::Open),
            WM_RBUTTONUP => {
                if let Some(id) = popup(hwnd) {
                    post(hwnd, Event::Menu(id));
                }
            }
            _ => {}
        },
        // 작업 관리자나 taskkill의 종료 요청도 릴레이를 정리한 뒤 끝낸다.
        WM_CLOSE => post(hwnd, Event::Cmd(Cmd::Quit)),
        WM_QUIT_NOW => {
            unsafe { DestroyWindow(hwnd) };
        }
        WM_QUERYENDSESSION => return 1,
        WM_ENDSESSION if w != 0 => {
            with(|a, _| a.shutdown());
        }
        WM_DESTROY => {
            with(|a, _| a.shell().remove());
            unsafe { PostQuitMessage(0) };
        }
        m if m == TASKBAR_CREATED.with(|v| *v) => {
            with(|a, _| {
                a.shell().status = None;
                a.redraw();
            });
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
    0
}

fn popup(hwnd: HWND) -> Option<MenuId> {
    let items = with(|a, _| a.view().menu())?;
    unsafe {
        let menu = CreatePopupMenu();
        for item in &items {
            match item {
                MenuItem::Line => AppendMenuW(menu, MF_SEPARATOR, 0, null()),
                MenuItem::Label(t) => AppendMenuW(menu, MF_GRAYED, 0, wide(t).as_ptr()),
                MenuItem::Item(id, t, on) => AppendMenuW(
                    menu,
                    if *on { MF_STRING } else { MF_GRAYED },
                    *id as usize,
                    wide(t).as_ptr(),
                ),
            };
        }
        SetMenuDefaultItem(menu, MenuId::Open as u32, 0);
        let mut p = POINT { x: 0, y: 0 };
        GetCursorPos(&mut p);
        // 메뉴 밖을 눌렀을 때 닫히려면 전면 창이어야 한다.
        SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            p.x,
            p.y,
            0,
            hwnd,
            null(),
        );
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        items.iter().find_map(|i| match i {
            MenuItem::Item(id, ..) if *id as i32 == picked => Some(*id),
            _ => None,
        })
    }
}

impl Tray {
    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: 1,
            ..unsafe { std::mem::zeroed() }
        }
    }

    fn remove(&mut self) {
        unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) };
    }
}

impl Shell for Tray {
    fn show(&mut self, view: &View) {
        let mut data = self.data();
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        data.uCallbackMessage = WM_TRAY;
        copy(&mut data.szTip, &view.tip);
        let old = self.icon;
        if self.status != Some(view.status) {
            let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
            self.icon = make_icon(&icon::tray(size, view.status.color()), size.min(64));
            self.status = Some(view.status);
        }
        data.hIcon = self.icon;
        unsafe {
            if Shell_NotifyIconW(NIM_MODIFY, &data) == 0 {
                Shell_NotifyIconW(NIM_ADD, &data);
            }
            if !old.is_null() && old != self.icon {
                DestroyIcon(old);
            }
        }
    }

    fn notify(&mut self, title: &str, text: &str) {
        let mut data = self.data();
        data.uFlags = NIF_INFO;
        data.dwInfoFlags = NIIF_WARNING;
        copy(&mut data.szInfoTitle, title);
        copy(&mut data.szInfo, text);
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }

    fn quit(&mut self) {
        unsafe { PostMessageW(self.hwnd, WM_QUIT_NOW, 0, 0) };
    }
}

fn copy<const N: usize>(dst: &mut [u16; N], text: &str) {
    for (d, s) in dst[..N - 1].iter_mut().zip(text.encode_utf16()) {
        *d = s;
    }
}

fn make_icon(rgba: &[u8], size: u32) -> HICON {
    let bgra: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[r, g, b, a]| [b, g, r, a])
        .collect();
    let mask = vec![0u8; (size.div_ceil(16) * 2 * size) as usize];
    unsafe {
        let color = CreateBitmap(size as i32, size as i32, 1, 32, bgra.as_ptr().cast());
        let mask = CreateBitmap(size as i32, size as i32, 1, 1, mask.as_ptr().cast());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask,
            hbmColor: color,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color);
        DeleteObject(mask);
        icon
    }
}
