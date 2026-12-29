use std::{
    process::{Command, ExitStatus, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(crate) fn run_command(
    command: &mut Command,
    timeout: Duration,
    failure: &str,
) -> Result<ExitStatus, String> {
    run_command_cancelable(command, timeout, failure, &AtomicBool::new(false))
}

pub(crate) fn run_command_cancelable(
    command: &mut Command,
    timeout: Duration,
    failure: &str,
    cancel: &AtomicBool,
) -> Result<ExitStatus, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("Обработка отменена.".into());
    }
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| {
            log::warn!("Could not start {:?}: {error}", command.get_program());
            failure.to_owned()
        })?;
    let deadline = Instant::now() + timeout;
    loop {
        if cancel.load(Ordering::Acquire) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Обработка отменена.".into());
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    log::warn!("{:?} exited with {status}", command.get_program());
                }
                return Ok(status);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            result => {
                match result {
                    Err(error) => {
                        log::warn!("Could not wait for {:?}: {error}", command.get_program())
                    }
                    _ => log::warn!("{:?} exceeded its time limit", command.get_program()),
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(failure.to_owned());
            }
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn cancellation_reaps_an_already_running_child() {
        let marker = tempfile::NamedTempFile::new().unwrap();
        let token = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let copy = token.clone();
        let path = marker.path().to_owned();
        let worker = std::thread::spawn(move || {
            let started = Instant::now();
            let status = run_command_cancelable(
                Command::new("/bin/sh")
                    .args(["-c", "echo started > \"$1\"; exec /bin/sleep 3", "test"])
                    .arg(path),
                Duration::from_secs(30),
                "cancelled",
                &copy,
            );
            (status, started.elapsed())
        });
        let until = Instant::now() + Duration::from_secs(5);
        while std::fs::metadata(marker.path()).unwrap().len() == 0 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(std::fs::metadata(marker.path()).unwrap().len() > 0);
        token.store(true, std::sync::atomic::Ordering::Release);
        let (status, elapsed) = worker.join().unwrap();
        assert!(status.is_err());
        assert!(
            elapsed < Duration::from_secs(2),
            "child was not promptly reaped"
        );
    }
}
