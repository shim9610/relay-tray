//! 릴레이 감시 프로세스 (`relay-tray --guard <claude> <인자...>`).
//!
//! 트레이는 감시 프로세스를 띄우고 표준 입력 파이프를 쥐고 있는다. 트레이가 정상 종료하든,
//! 강제 종료되든, 충돌하든 파이프는 OS가 닫으므로 감시 프로세스가 반드시 알게 된다.
//! 감시 프로세스가 먼저 죽는 경우는 `os`의 안전장치가 맡는다.
use crate::os;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

/// 정상 종료를 기다리는 시간. 지나면 강제로 끝낸다.
pub const GRACE: Duration = Duration::from_secs(8);

enum Event {
    Stop,
    Exit(i32),
}

pub fn run(mut args: impl Iterator<Item = std::ffi::OsString>) -> i32 {
    let Some(program) = args.next() else { return 2 };
    let (tx, rx) = channel();

    let stop = tx.clone();
    std::thread::spawn(move || {
        // 내용은 쓰지 않는다. 파이프가 닫히는 것만 기다린다.
        let _ = std::io::copy(&mut std::io::stdin().lock().take(u64::MAX), &mut std::io::sink());
        let _ = stop.send(Event::Stop);
    });
    let stop = tx.clone();
    os::on_terminate(move || {
        let _ = stop.send(Event::Stop);
    });

    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null());
    let mut leash = match os::Leash::new(&mut cmd) {
        Ok(leash) => leash,
        Err(e) => {
            eprintln!("Error: {e}");
            return 1;
        }
    };
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            eprintln!("Error: {e}");
            return 1;
        }
    };
    let pid = child.id();
    leash.started(pid);
    std::thread::spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(-1);
        let _ = tx.send(Event::Exit(code));
    });

    let code = match rx.recv() {
        Ok(Event::Exit(code)) => code,
        _ => {
            let tree = leash.interrupt(pid);
            let code = loop {
                match rx.recv_timeout(GRACE) {
                    Ok(Event::Exit(code)) => break code,
                    Ok(Event::Stop) => {}
                    Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break 1,
                }
            };
            leash.kill(tree);
            code
        }
    };
    leash.sweep(pid);
    code
}
