//! Volume of the default output, on PipeWire or PulseAudio.

use crate::command::{exists, run};
use std::io::{BufRead, BufReader};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volume {
    pub percent: u16,
    pub muted: bool,
}

/// `Volume: 0.45 [MUTED]`
fn parse_wpctl(out: &str) -> Option<Volume> {
    let level: f64 = out.split_whitespace().nth(1)?.parse().ok()?;
    Some(Volume {
        percent: (level * 100.0).round() as u16,
        muted: out.contains("[MUTED]"),
    })
}

/// `Volume: front-left: 29491 /  45% / -20.81 dB, ...` and `Mute: no`
fn parse_pactl(volume: &str, mute: &str) -> Option<Volume> {
    let percent = volume
        .split_whitespace()
        .find_map(|w| w.strip_suffix('%'))?
        .parse()
        .ok()?;
    Some(Volume {
        percent,
        muted: mute.trim() == "Mute: yes",
    })
}

const WP_SINK: &str = "@DEFAULT_AUDIO_SINK@";
const PA_SINK: &str = "@DEFAULT_SINK@";

fn with_wpctl() -> Option<Volume> {
    run("wpctl", &["get-volume", WP_SINK], None)
        .ok()
        .and_then(|out| parse_wpctl(&out))
}

fn with_pactl() -> Option<Volume> {
    let volume = run("pactl", &["get-sink-volume", PA_SINK], None).ok()?;
    let mute = run("pactl", &["get-sink-mute", PA_SINK], None).ok()?;
    parse_pactl(&volume, &mute)
}

/// `None` while there is no sound server or output.
fn read() -> Option<Volume> {
    with_pactl().or_else(with_wpctl)
}

fn write(v: Volume) {
    let (percent, mute) = (format!("{}%", v.percent), if v.muted { "1" } else { "0" });
    if run("pactl", &["set-sink-volume", PA_SINK, &percent], None).is_ok() {
        let _ = run("pactl", &["set-sink-mute", PA_SINK, mute], None);
    } else {
        let _ = run("wpctl", &["set-volume", WP_SINK, &percent], None);
        let _ = run("wpctl", &["set-mute", WP_SINK, mute], None);
    }
}

/// Changes the volume from another thread.
#[derive(Clone)]
pub struct Control {
    wanted: Sender<Volume>,
    pending: Arc<AtomicUsize>,
}

impl Control {
    pub fn set(&self, v: Volume) {
        self.pending.fetch_add(1, Ordering::AcqRel);
        let _ = self.wanted.send(v);
    }
}

/// Calls `report` now and on every change, whoever makes it.
pub fn watch(report: impl Fn(Option<Volume>) + Send + Sync + 'static) -> Control {
    let (wanted, requests) = channel::<Volume>();
    let pending = Arc::new(AtomicUsize::new(0));
    let control = Control {
        wanted,
        pending: pending.clone(),
    };
    let report = Arc::new(report);

    // While our own changes are on their way, what we read is already old.
    let (busy, publish) = (pending.clone(), report.clone());
    let refresh = move || {
        let v = read();
        if busy.load(Ordering::Acquire) == 0 {
            publish(v);
        }
        v.is_some()
    };
    let after_write = refresh.clone();
    std::thread::spawn(move || {
        while let Ok(first) = requests.recv() {
            // Turning the wheel fast queues many: only the last one matters.
            let queue: Vec<Volume> = std::iter::once(first).chain(requests.try_iter()).collect();
            write(queue[queue.len() - 1]);
            pending.fetch_sub(queue.len(), Ordering::AcqRel);
            after_write();
        }
    });
    std::thread::spawn(move || {
        let events = exists("pactl");
        if !events && !exists("wpctl") {
            return;
        }
        loop {
            let working = refresh();
            if working && events {
                follow(&refresh);
            }
            // No server yet, a server that went away, or no way to follow it.
            std::thread::sleep(Duration::from_secs(if working { 5 } else { 30 }));
        }
    });
    control
}

/// Waits for changes with `pactl subscribe`, until the server goes away.
fn follow(refresh: &impl Fn() -> bool) {
    let mut cmd = Command::new("pactl");
    cmd.arg("subscribe").env("LC_ALL", "C.UTF-8");
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // SAFETY: a single system call, allowed between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            // Never outlive us, not even if we are killed.
            let signal = rustix::process::Signal::TERM;
            rustix::process::set_parent_process_death_signal(Some(signal)).map_err(Into::into)
        });
    }
    let Ok(mut child) = cmd.spawn() else { return };
    let Some(out) = child.stdout.take() else { return };
    // A change made before the subscription took effect would go unnoticed.
    std::thread::sleep(Duration::from_millis(300));
    refresh();
    for line in BufReader::new(out).lines().map_while(Result::ok) {
        // Our own `pactl` calls show up as "client" events: those must not count.
        if line.contains(" on sink #") || line.contains(" on server") {
            refresh();
        }
    }
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_output() {
        assert_eq!(
            parse_wpctl("Volume: 0.45\n"),
            Some(Volume {
                percent: 45,
                muted: false
            })
        );
        assert_eq!(
            parse_wpctl("Volume: 1.20 [MUTED]\n"),
            Some(Volume {
                percent: 120,
                muted: true
            })
        );
        assert_eq!(parse_wpctl(""), None);
        let out = "Volume: front-left: 29491 /  45% / -20.81 dB,   front-right: 29491 /  45% / -20.81 dB\n";
        assert_eq!(
            parse_pactl(out, "Mute: yes\n"),
            Some(Volume {
                percent: 45,
                muted: true
            })
        );
    }
}
