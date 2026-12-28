//! Network, volume and battery on the taskbar. An app with no window of its
//! own: clicking an item opens a small panel. It only uses the public kit.

mod battery;
mod command;
mod network;
mod volume;

use battery::{Battery, State};
use network::{Failure, Link, Network, Security, Wifi};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use tiriva_kit::i18n::{tr, trf};
use tiriva_kit::{buttons, canvas, list, password, styled, text};
use tiriva_kit::{App, Color, Event, Handle, Item, Look, MouseAction, Span, Style, TrayItem, Widget};
use volume::{Control, Volume};

const LOCALES: &[(&str, &str)] = &[
    ("es", include_str!("../locales/es.json")),
    ("pt", include_str!("../locales/pt.json")),
];
const STEP: u16 = 5;
const LOW: u8 = 15;
const VERY_LOW: u8 = 10;

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Network,
    Volume,
    Battery,
}

/// What the threads find out.
#[derive(Default)]
struct Found {
    battery: Option<Battery>,
    volume: Option<Volume>,
    link: Link,
    address: Option<String>,
    wifi: Option<Wifi>,
    /// Why there is no `wifi`.
    missing: &'static str,
    /// Changes with every new list; discards clicks made on the old one.
    generation: u32,
    /// Name of the selected network.
    chosen: Option<String>,
    scanning: bool,
    /// Connecting, for example: what to say meanwhile.
    busy: Option<String>,
    error: Option<String>,
    /// This network needs a password; the flag says the last one was wrong.
    asking: Option<(Network, bool)>,
}

struct Status {
    /// `/`, or a folder with fake `sys` and `proc` for tests.
    root: PathBuf,
    found: Arc<Mutex<Found>>,
    handle: Option<Handle>,
    control: Option<Control>,
    panel: Option<Panel>,
    typed: String,
    /// Width and height of the bar in the volume and battery panels.
    bar: (u16, u16),
}

fn bars(strength: u8) -> &'static str {
    match strength {
        0..=24 => "▂   ",
        25..=49 => "▂▄  ",
        50..=74 => "▂▄▆ ",
        _ => "▂▄▆█",
    }
}

fn gauge(percent: u16, (width, height): (u16, u16)) -> Vec<Vec<Span>> {
    let full = (percent.min(100) as usize * width as usize + 50) / 100;
    let empty = (width as usize).saturating_sub(full);
    let part = |symbol: &str, n, color| Span {
        text: symbol.repeat(n),
        look: Look {
            fg: Some(Color::Index(color)),
            ..Look::default()
        },
    };
    vec![vec![part("█", full, 4), part("░", empty, 8)]; height as usize]
}

impl Status {
    fn new() -> Self {
        Status {
            root: std::env::var_os("TIRIVA_SYSROOT").map_or_else(|| "/".into(), PathBuf::from),
            found: Arc::default(),
            handle: None,
            control: None,
            panel: None,
            typed: String::new(),
            bar: (1, 1),
        }
    }

    fn found(&self) -> MutexGuard<'_, Found> {
        self.found.lock().unwrap()
    }

    /// Runs something slow on a thread, showing `message` until it ends.
    fn work(&self, message: &str, job: impl FnOnce(&Mutex<Found>) + Send + 'static) {
        let Some(handle) = self.handle.clone() else { return };
        let mut f = self.found();
        if f.busy.is_some() {
            return;
        }
        f.busy = Some(message.into());
        f.error = None;
        drop(f);
        let found = self.found.clone();
        std::thread::spawn(move || {
            job(&found);
            found.lock().unwrap().busy = None;
            handle.wake("");
        });
    }

    fn scan(&self) {
        if let Some(handle) = self.handle.clone() {
            scan(self.found.clone(), handle, self.root.clone());
        }
    }

    fn connect(&mut self, network: Network, password: Option<String>) {
        let message = trf("Connecting to {name}…", &[("name", &network.ssid)]);
        let root = self.root.clone();
        self.work(&message, move |found| {
            let result = network::connect(&network, password.as_deref());
            let mut f = found.lock().unwrap();
            match result {
                Ok(()) => f.asking = None,
                Err(Failure::BadPassword) => f.asking = Some((network, password.is_some())),
                Err(Failure::Other(e)) => {
                    f.asking = None;
                    f.error = Some(e);
                }
            }
            let error = f.error.take();
            drop(f);
            load_wifi(found, &root, false);
            if error.is_some() {
                found.lock().unwrap().error = error;
            }
        });
        self.typed.clear();
    }

    /// `false` if the click was on a list that is no longer there.
    fn select(&self, index: usize, key: &str) -> bool {
        let mut f = self.found();
        let current = key == f.generation.to_string();
        if current {
            f.chosen = f
                .wifi
                .as_ref()
                .and_then(|w| w.networks.get(index))
                .map(|n| n.ssid.clone());
        }
        current
    }

    /// Connects to the selected network, asking for a password if needed.
    fn choose(&mut self) {
        let mut f = self.found();
        let networks = f.wifi.as_ref().map_or(&[][..], |w| &w.networks);
        let chosen = networks
            .iter()
            .find(|n| Some(&n.ssid) == f.chosen.as_ref())
            .or(networks.first());
        let Some(n) = chosen.cloned() else { return };
        if n.in_use || f.busy.is_some() {
            return;
        }
        if n.security == Security::Password && !n.saved {
            f.asking = Some((n, false));
            return;
        }
        drop(f);
        self.connect(n, None);
    }

    fn submit(&mut self) {
        let asking = self.found().asking.clone();
        if let (Some((network, _)), false) = (asking, self.typed.is_empty()) {
            let password = std::mem::take(&mut self.typed);
            self.connect(network, Some(password));
        }
    }

    fn change_volume(&self, change: impl FnOnce(&mut Volume)) {
        let mut f = self.found();
        let (Some(v), Some(control)) = (&mut f.volume, &self.control) else {
            return;
        };
        let before = *v;
        change(v);
        if *v != before {
            control.set(*v);
        }
    }

    fn step(&self, up: bool) {
        self.change_volume(|v| {
            v.percent = if up {
                v.percent.max((v.percent + STEP).min(100))
            } else {
                v.percent.saturating_sub(STEP)
            };
            v.muted &= !up;
        });
    }

    fn slide(&self, x: u16) {
        let last = self.bar.0.saturating_sub(1).max(1) as u32;
        self.change_volume(|v| {
            v.percent = ((x as u32 * 100 + last / 2) / last).min(100) as u16;
            v.muted = false;
        });
    }

    /// Clicking an item opens its panel; clicking again closes it.
    fn toggle(&mut self, panel: Panel) {
        self.panel = if self.panel == Some(panel) { None } else { Some(panel) };
        match self.panel {
            Some(Panel::Network) => {
                let mut f = self.found();
                (f.asking, f.error, f.address) = (None, None, network::address());
                drop(f);
                self.scan();
            }
            Some(Panel::Battery) => self.found().battery = battery::read(&self.root),
            _ => {}
        }
    }

    fn button(&mut self, id: &str) {
        match id {
            "connect" => self.choose(),
            "scan" => self.scan(),
            "radio" => {
                let on = !self.found().wifi.as_ref().is_some_and(|w| w.enabled);
                let message = if on {
                    tr("Turning Wi-Fi on…")
                } else {
                    tr("Turning Wi-Fi off…")
                };
                let Some(handle) = self.handle.clone() else { return };
                let (shared, root) = (self.found.clone(), self.root.clone());
                self.work(message, move |found| match network::set_wifi(on) {
                    Ok(()) => {
                        load_wifi(found, &root, false);
                        if on {
                            scan(shared, handle, root);
                        }
                    }
                    Err(e) => found.lock().unwrap().error = Some(e),
                });
            }
            "submit" => self.submit(),
            "cancel" => self.found().asking = None,
            "mute" => self.change_volume(|v| v.muted = !v.muted),
            "down" => self.step(false),
            "up" => self.step(true),
            _ => {}
        }
    }

    fn network_view(&self) -> Vec<Widget> {
        let f = self.found();
        if let (Some((network, wrong)), None) = (&f.asking, &f.busy) {
            return vec![
                text(trf("Password for \"{name}\":", &[("name", &network.ssid)])),
                password("password"),
                styled(if *wrong { tr("Wrong password") } else { "" }, Style::Error),
                buttons(&[("submit", tr("Connect")), ("cancel", tr("Cancel"))]),
            ];
        }
        let wifi_name = f
            .wifi
            .iter()
            .flat_map(|w| &w.networks)
            .find(|n| n.in_use)
            .map(|n| n.ssid.clone());
        let state = match f.link {
            Link::Offline => tr("Not connected").to_string(),
            Link::Wired => tr("Connected by cable").to_string(),
            Link::Wifi(_) => match wifi_name {
                Some(name) => trf("Connected to {name}", &[("name", &name)]),
                None => tr("Connected by Wi-Fi").to_string(),
            },
        };
        let mut body = vec![styled(state, Style::Strong)];
        if let (Some(a), true) = (&f.address, f.link != Link::Offline) {
            body.push(styled(trf("Address: {address}", &[("address", a)]), Style::Dim));
        }
        let items = f.wifi.iter().flat_map(|w| &w.networks).map(|n| {
            let mark = if n.in_use { "✓" } else { " " };
            let lock = if n.saved || n.security == Security::Open {
                ""
            } else {
                "* "
            };
            Item {
                text: format!("{mark} {}", n.ssid),
                detail: format!("{lock}{}", bars(n.strength)),
                ..Item::default()
            }
        });
        let mut networks = f.wifi.iter().flat_map(|w| &w.networks);
        let selected = networks.position(|n| Some(&n.ssid) == f.chosen.as_ref()).unwrap_or(0);
        body.push(list("networks", items).selected(selected).key(f.generation.to_string()));
        body.push(match (&f.error, &f.busy, &f.wifi) {
            (Some(e), ..) => styled(e, Style::Error),
            (_, Some(b), _) => styled(b, Style::Dim),
            _ if f.scanning => styled(tr("Looking for networks…"), Style::Dim),
            (_, _, None) => styled(f.missing, Style::Dim),
            _ => styled(tr("* needs a password"), Style::Dim),
        });
        if let Some(w) = &f.wifi {
            let radio = if w.enabled {
                tr("Turn Wi-Fi off")
            } else {
                tr("Turn Wi-Fi on")
            };
            body.push(buttons(&[
                ("connect", tr("Connect")),
                ("scan", tr("Refresh")),
                ("radio", radio),
            ]));
        }
        body
    }

    fn volume_view(&self) -> Vec<Widget> {
        let Some(v) = self.found().volume else {
            return vec![text(tr("No sound output"))];
        };
        let label = if v.muted {
            trf("{n}% (muted)", &[("n", &v.percent)])
        } else {
            format!("{}%", v.percent)
        };
        let mute = if v.muted { tr("Unmute") } else { tr("Mute") };
        vec![
            styled(label, Style::Strong),
            canvas("slider", gauge(if v.muted { 0 } else { v.percent }, self.bar)),
            text(""),
            buttons(&[("down", "-"), ("up", "+"), ("mute", mute)]),
        ]
    }

    fn battery_view(&self) -> Vec<Widget> {
        let Some(b) = self.found().battery else {
            return vec![text(tr("No battery"))];
        };
        let state = match b.state {
            State::Charging => tr("Charging"),
            State::Discharging => tr("On battery"),
            State::Full => tr("Fully charged"),
            State::Idle => tr("Plugged in, not charging"),
        };
        let left = b.minutes.map_or(String::new(), |m| {
            let (hours, minutes) = (m / 60, format!("{:02}", m % 60));
            let time: tiriva_kit::i18n::Args = &[("h", &hours), ("m", &minutes)];
            if b.state == State::Charging {
                trf("{h}h{m} until full", time)
            } else {
                trf("{h}h{m} left", time)
            }
        });
        vec![
            styled(format!("{}%", b.percent), Style::Strong),
            canvas("gauge", gauge(b.percent as u16, self.bar)),
            text(state),
            styled(left, Style::Dim),
        ]
    }
}

/// Shows the networks already known, then looks for more on a thread.
fn scan(found: Arc<Mutex<Found>>, handle: Handle, root: PathBuf) {
    if std::mem::replace(&mut found.lock().unwrap().scanning, true) {
        return;
    }
    std::thread::spawn(move || {
        load_wifi(&found, &root, false);
        handle.wake("");
        // An adapter that was just turned on takes a while to find anything.
        for _ in 0..3 {
            load_wifi(&found, &root, true);
            let searching = |w: &Wifi| w.enabled && w.networks.is_empty();
            if !found.lock().unwrap().wifi.as_ref().is_some_and(searching) {
                break;
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        found.lock().unwrap().scanning = false;
        handle.wake("");
    });
}

fn load_wifi(found: &Mutex<Found>, root: &Path, scan: bool) {
    let missing = if !network::has_wifi(root) {
        tr("This computer has no Wi-Fi adapter")
    } else if !command::exists("nmcli") {
        tr("Choosing a Wi-Fi network needs NetworkManager")
    } else {
        ""
    };
    let wifi = if missing.is_empty() {
        network::wifi(scan).map(Some)
    } else {
        Ok(None)
    };
    let mut f = found.lock().unwrap();
    f.address = network::address();
    f.missing = missing;
    f.generation += 1;
    match wifi {
        Ok(w) => f.wifi = w,
        Err(e) => {
            f.wifi = None;
            f.error = Some(e);
        }
    }
}

impl App for Status {
    fn title(&self) -> String {
        match self.panel {
            Some(Panel::Network) | None => tr("Network"),
            Some(Panel::Volume) => tr("Volume"),
            Some(Panel::Battery) => tr("Battery"),
        }
        .into()
    }

    fn size(&self) -> (u16, u16) {
        match self.panel {
            Some(Panel::Network) | None => (48, 16),
            _ => (36, 7),
        }
    }

    fn visible(&self) -> bool {
        self.panel.is_some()
    }

    fn tray(&self) -> Vec<TrayItem> {
        let f = self.found();
        let item = |id: &str, text: String, style| TrayItem {
            id: id.into(),
            text,
            style,
        };
        let mut out = vec![match f.link {
            Link::Offline => item("network", tr("Offline").into(), Style::Dim),
            Link::Wired => item("network", tr("Wired").into(), Style::Normal),
            Link::Wifi(s) => item("network", format!("Wi-Fi {}", bars(s.unwrap_or(100))), Style::Normal),
        }];
        if let Some(v) = f.volume {
            out.push(match v.muted {
                true => item("volume", tr("Muted").into(), Style::Dim),
                false => item("volume", trf("Vol {n}%", &[("n", &v.percent)]), Style::Normal),
            });
        }
        if let Some(b) = f.battery {
            let low = b.state == State::Discharging && b.percent <= LOW;
            let charging = if b.state == State::Charging { "+" } else { "" };
            let text = trf("Bat {n}%", &[("n", &b.percent)]) + charging;
            out.push(item("battery", text, if low { Style::Error } else { Style::Normal }));
        }
        out
    }

    fn start(&mut self, handle: Handle) {
        let found = self.found.clone();
        let wake = handle.clone();
        self.control = Some(volume::watch(move |v| {
            found.lock().unwrap().volume = v;
            wake.wake("");
        }));

        let (found, wake, root) = (self.found.clone(), handle.clone(), self.root.clone());
        std::thread::spawn(move || loop {
            let now = network::link(&root).1;
            let old = std::mem::replace(&mut found.lock().unwrap().link, now);
            if old != now {
                wake.wake("");
            }
            std::thread::sleep(Duration::from_secs(3));
        });

        let (found, wake, root) = (self.found.clone(), handle.clone(), self.root.clone());
        std::thread::spawn(move || {
            let mut warned = false;
            loop {
                let now = battery::read(&root);
                let old = std::mem::replace(&mut found.lock().unwrap().battery, now);
                if old != now {
                    wake.wake("");
                }
                let very_low = now.filter(|b| b.state == State::Discharging && b.percent <= VERY_LOW);
                if let (Some(b), false) = (very_low, warned) {
                    wake.notify(trf("Battery low: {n}%", &[("n", &b.percent)]));
                }
                warned = very_low.is_some();
                std::thread::sleep(Duration::from_secs(10));
            }
        });
        self.handle = Some(handle);
    }

    fn update(&mut self, ev: Event) {
        match ev {
            Event::Tray { id, action } => match (id.as_str(), action) {
                ("volume", MouseAction::WheelUp) => self.step(true),
                ("volume", MouseAction::WheelDown) => self.step(false),
                ("network", MouseAction::Down) => self.toggle(Panel::Network),
                ("volume", MouseAction::Down) => self.toggle(Panel::Volume),
                ("battery", MouseAction::Down) => self.toggle(Panel::Battery),
                _ => {}
            },
            Event::Close => self.panel = None,
            Event::Button { id } => self.button(&id),
            Event::CanvasSize { width, height, .. } => self.bar = (width, height),
            Event::Mouse { id, action, x, .. } if id == "slider" => match action {
                MouseAction::Down | MouseAction::Drag => self.slide(x),
                MouseAction::WheelUp => self.step(true),
                MouseAction::WheelDown => self.step(false),
                MouseAction::Up => {}
            },
            Event::Select { index, key, .. } => {
                self.select(index, &key);
            }
            Event::Activate { index, key, .. } => {
                if self.select(index, &key) {
                    self.choose();
                }
            }
            Event::Change { value, .. } => self.typed = value,
            Event::Submit { value, .. } => {
                self.typed = value;
                self.submit();
            }
            Event::Key { key } => match (key.as_str(), self.panel) {
                ("Esc", Some(Panel::Network)) if self.found().asking.is_some() => self.button("cancel"),
                ("Esc", _) => self.panel = None,
                ("Left" | "Down" | "-", Some(Panel::Volume)) => self.step(false),
                ("Right" | "Up" | "+", Some(Panel::Volume)) => self.step(true),
                ("m", Some(Panel::Volume)) => self.button("mute"),
                _ => {}
            },
            _ => {}
        }
    }

    fn view(&self) -> Vec<Widget> {
        match self.panel {
            Some(Panel::Network) => self.network_view(),
            Some(Panel::Volume) => self.volume_view(),
            Some(Panel::Battery) => self.battery_view(),
            None => vec![],
        }
    }
}

fn main() {
    tiriva_kit::i18n::init("status", LOCALES);
    tiriva_kit::run(Status::new());
}

#[cfg(test)]
mod tests {
    #[test]
    fn translations_are_complete() {
        let sources = [include_str!("main.rs"), include_str!("network.rs")];
        assert_eq!(tiriva_kit::i18n::audit(&sources, super::LOCALES), Vec::<String>::new());
    }
}
