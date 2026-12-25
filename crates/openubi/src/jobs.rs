// SPDX-License-Identifier: GPL-3.0-or-later
//! Work done by processes of this same program: downloads, games, and
//! setting up the official client. Their output goes to a log file, which is
//! read along here; so a game goes on when the window is closed.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc::{UnboundedReceiver, unbounded};
use openubi_engine::config;

#[derive(Debug, Clone)]
pub enum Event {
    Started(u32),
    Progress { done: u64, total: u64 },
    Line(String),
    /// Its exit status, and the last error it wrote.
    Ended { status: i32, error: String },
}

/// This program, for running it again and for desktop entries.
pub fn program() -> PathBuf {
    std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| "openubi".into())
}

/// Runs `openubi <args>`, logging to `logs/<name>.log`. With `bound` it ends
/// together with this window.
pub fn run(name: &str, args: Vec<String>, bound: bool) -> UnboundedReceiver<Event> {
    let (events, receiver) = unbounded();
    let name = name.to_owned();
    std::thread::spawn(move || {
        let send = |event| {
            let _ = events.unbounded_send(event);
        };
        let failed = |error: std::io::Error| Event::Ended { status: 1, error: error.to_string() };
        let (mut child, mut log) = match start(&name, &args, bound) {
            Ok(started) => started,
            Err(error) => return send(failed(error)),
        };
        send(Event::Started(child.id()));
        let mut pending = Vec::new();
        let mut error = String::new();
        loop {
            // Asked before reading, so nothing written before the end is missed.
            let ended = child.try_wait();
            let mut fresh = Vec::new();
            let _ = log.read_to_end(&mut fresh);
            pending.extend(fresh);
            while let Some(end) = pending.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = pending.drain(..=end).collect();
                let line = String::from_utf8_lossy(&line).trim_end().to_owned();
                match line.strip_prefix("Error: ") {
                    Some(text) => error = text.to_owned(),
                    None => send(progress(&line).unwrap_or(Event::Line(line))),
                }
            }
            match ended {
                Ok(Some(status)) => return send(Event::Ended { status: status.code().unwrap_or(-1), error }),
                Ok(None) => std::thread::sleep(Duration::from_millis(250)),
                Err(error) => return send(failed(error)),
            }
        }
    });
    receiver
}

fn start(name: &str, args: &[String], bound: bool) -> std::io::Result<(std::process::Child, File)> {
    let dir = config::data_dir().map_err(std::io::Error::other)?.join("logs");
    std::fs::create_dir_all(&dir)?;
    let log = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(dir.join(format!("{name}.log")))?;
    log.set_len(0)?;
    let mut command = Command::new(program());
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log.try_clone()?)
        .process_group(0);
    if bound {
        // SAFETY: prctl is async-signal-safe. The signal comes when the
        // thread that starts the child ends, which stays until the child has.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }
    let child = command.spawn()?;
    // A handle of its own: the children move the shared one as they write.
    let mut reader = File::open(dir.join(format!("{name}.log")))?;
    reader.seek(SeekFrom::Start(0))?;
    Ok((child, reader))
}

/// Ends a download. What it has finished is kept.
pub fn stop(pid: u32) {
    // SAFETY: plain system call, on the group that `start` made.
    unsafe { libc::killpg(pid as i32, libc::SIGTERM) };
}

/// Reads `  [123/456 B] ...`.
fn progress(line: &str) -> Option<Event> {
    let (numbers, _) = line.trim_start().strip_prefix('[')?.split_once(" B]")?;
    let (done, total) = numbers.split_once('/')?;
    Some(Event::Progress { done: done.parse().ok()?, total: total.parse().ok()? })
}

/// Download speed over the last seconds.
#[derive(Debug, Clone, Default)]
pub struct Speed(Vec<(Instant, u64)>);

impl Speed {
    pub fn add(&mut self, now: Instant, done: u64) {
        self.0.push((now, done));
        self.0.retain(|(at, _)| now.duration_since(*at) < Duration::from_secs(12));
    }

    pub fn bytes_per_second(&self) -> Option<u64> {
        let ((from, first), (to, last)) = (self.0.first()?, self.0.last()?);
        let seconds = to.duration_since(*from).as_secs_f64();
        (seconds > 0.5).then(|| (last.saturating_sub(*first) as f64 / seconds) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_downloads_progress() {
        let Some(Event::Progress { done, total }) = progress("  [4194304/9000000 B] 0.00/0.01 GB \u{2014} a.pak") else {
            panic!("not read");
        };
        assert_eq!((done, total), (4_194_304, 9_000_000));
        assert!(progress("[launch] using Proton: x").is_none());
    }

    #[test]
    fn measures_speed() {
        let mut speed = Speed::default();
        let start = Instant::now();
        assert_eq!(speed.bytes_per_second(), None);
        speed.add(start, 0);
        speed.add(start + Duration::from_secs(2), 2_000_000);
        assert_eq!(speed.bytes_per_second(), Some(1_000_000));
    }
}
