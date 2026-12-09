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
        .map_err(|error| {
            log::warn!("Could not start {:?}: {error}", command.get_program());
            failure.to_owned()
        })?;
    let deadline = Instant::now() + timeout;
    loop {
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
