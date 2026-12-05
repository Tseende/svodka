use std::{
    process::{Command, ExitStatus, Stdio},
    time::{Duration, Instant},
};

pub(crate) fn run_command(
    command: &mut Command,
    timeout: Duration,
    failure: &str,
) -> Result<ExitStatus, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| failure.to_owned())?;
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(failure.to_owned());
            }
        }
    }
}
