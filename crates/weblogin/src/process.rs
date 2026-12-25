// SPDX-License-Identifier: GPL-3.0-or-later
//! Owning a browser process so that it never outlives its [`crate::Window`].

use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::Error;

/// How often an exit is polled for.
const POLL: Duration = Duration::from_millis(50);

/// A browser started in its own process group.
///
/// The group is what gets killed: browsers start helpers (content
/// processes, crash handlers) and are often started through wrapper
/// scripts, and none of those may survive the window. The leader is kept
/// unreaped until the very end, so the group id cannot be reused by an
/// unrelated process while we might still signal it.
pub(crate) struct BrowserProcess {
    child: Child,
    reaped: bool,
}

impl BrowserProcess {
    pub(crate) fn spawn(mut command: Command, program: &Path) -> Result<BrowserProcess, Error> {
        command
            .stdin(Stdio::null())
            // Browsers are chatty on both streams, and nothing there is
            // needed: the automation channel reports everything.
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        BrowserProcess::start(command, program)
    }

    fn start(mut command: Command, program: &Path) -> Result<BrowserProcess, Error> {
        let child = command.process_group(0).spawn().map_err(|source| Error::Launch {
            program: program.to_path_buf(),
            source,
        })?;
        Ok(BrowserProcess { child, reaped: false })
    }

    #[cfg(test)]
    pub(crate) fn id(&self) -> u32 {
        self.child.id()
    }

    /// Whether the browser has exited, without reaping it.
    pub(crate) fn has_exited(&self) -> bool {
        if self.reaped {
            return true;
        }
        // SAFETY: siginfo_t is plain data, for which all zeroes is valid.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: waitid only writes into `info`. WNOWAIT leaves the child
        // waitable, so `Child::wait` still reaps it later.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                self.child.id(),
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if rc != 0 {
            // ECHILD: nothing left to wait for. EINTR: ask again next time.
            return io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD);
        }
        // With WNOHANG and nothing exited yet, si_pid stays zero.
        // SAFETY: waitid filled in a SIGCHLD record, which has si_pid.
        unsafe { info.si_pid() != 0 }
    }

    /// Waits up to `timeout` for the browser to exit on its own.
    pub(crate) fn wait_for_exit(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            if self.has_exited() {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(POLL);
        }
    }

    /// Kills whatever is left of the process group and reaps the leader.
    pub(crate) fn kill_and_reap(&mut self) -> io::Result<()> {
        if self.reaped {
            return Ok(());
        }
        let group = self.child.id() as libc::pid_t;
        // SAFETY: plain system call. The group id is our unreaped child's
        // pid (process_group(0)), so it cannot name anyone else's group.
        // ESRCH just means the group is already empty.
        unsafe { libc::killpg(group, libc::SIGKILL) };
        self.child.wait()?;
        self.reaped = true;
        Ok(())
    }
}

impl Drop for BrowserProcess {
    fn drop(&mut self) {
        let _ = self.kill_and_reap();
    }
}

/// What `command` prints on stdout, if it exits successfully within
/// `timeout`. Killed (with its process group) otherwise.
pub(crate) fn output_with_timeout(mut command: Command, timeout: Duration) -> Option<String> {
    command
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    // Read on a thread, so a program that writes a lot cannot block on a
    // full pipe while we wait for it to exit.
    let reader = thread::spawn(move || {
        let mut text = String::new();
        stdout.read_to_string(&mut text).ok().map(|_| text)
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL),
            _ => break None,
        }
    };
    let Some(status) = status else {
        // SAFETY: plain system call on the group of our own unreaped child.
        unsafe { libc::killpg(child.id() as libc::pid_t, libc::SIGKILL) };
        let _ = child.wait();
        return None;
    };
    // A helper the program left running may hold stdout open; don't wait
    // for it forever.
    let text = loop {
        if reader.is_finished() {
            break reader.join().ok().flatten();
        }
        if Instant::now() >= deadline {
            break None;
        }
        thread::sleep(POLL);
    };
    status.success().then_some(text).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_output_of_quick_commands() {
        let mut command = Command::new("sh");
        command.args(["-c", "echo 'Mozilla Firefox 161.0'"]);
        assert_eq!(
            output_with_timeout(command, Duration::from_secs(5)).as_deref(),
            Some("Mozilla Firefox 161.0\n")
        );

        let mut failing = Command::new("sh");
        failing.args(["-c", "echo text; exit 3"]);
        assert_eq!(output_with_timeout(failing, Duration::from_secs(5)), None);
    }

    #[test]
    fn gives_up_on_hanging_commands() {
        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30"]);
        let start = Instant::now();
        assert_eq!(output_with_timeout(command, Duration::from_millis(200)), None);
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn notices_exit_without_reaping_and_kills_on_drop() {
        let mut command = Command::new("sh");
        command.args(["-c", "exit 0"]);
        let process = BrowserProcess::spawn(command, Path::new("sh")).unwrap();
        assert!(process.wait_for_exit(Duration::from_secs(5)));
        // Still a zombie: the pid stays ours until the drop reaps it.
        assert!(Path::new(&format!("/proc/{}", process.id())).exists());
        drop(process);

        let mut command = Command::new("sh");
        command.args(["-c", "sleep 30"]);
        let mut process = BrowserProcess::spawn(command, Path::new("sh")).unwrap();
        assert!(!process.has_exited());
        process.kill_and_reap().unwrap();
        assert!(process.has_exited());
    }
}
