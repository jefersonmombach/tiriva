//! Battery level, straight from the kernel.

use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Charging,
    Discharging,
    Full,
    /// Plugged in, but holding its charge.
    Idle,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub state: State,
    /// Until empty or full, whichever it is heading to.
    pub minutes: Option<u32>,
}

/// Every battery of the computer as a single one. `None` if it has none.
/// `root` is `/`, except in tests.
pub fn read(root: &Path) -> Option<Battery> {
    let (mut now, mut full, mut rate) = (0.0, 0.0, 0.0);
    let (mut percents, mut states) = (vec![], vec![]);
    for dir in std::fs::read_dir(root.join("sys/class/power_supply"))
        .ok()?
        .flatten()
        .map(|e| e.path())
    {
        let text = |name: &str| {
            std::fs::read_to_string(dir.join(name))
                .ok()
                .map(|s| s.trim().to_string())
        };
        let number = |name: &str| text(name)?.parse::<f64>().ok().map(f64::abs);
        // "Device" is the battery of a mouse, a headset...
        if text("type").as_deref() != Some("Battery") || text("scope").is_some_and(|s| s == "Device") {
            continue;
        }
        let Some(percent) = number("capacity") else { continue };
        percents.push(percent);
        states.push(text("status").unwrap_or_default());
        // Drivers report energy (with power) or charge (with current).
        now += number("energy_now").or_else(|| number("charge_now")).unwrap_or(0.0);
        full += number("energy_full").or_else(|| number("charge_full")).unwrap_or(0.0);
        rate += number("power_now").or_else(|| number("current_now")).unwrap_or(0.0);
    }
    if percents.is_empty() {
        return None;
    }
    let any = |s: &str| states.iter().any(|x| x == s);
    let state = if any("Charging") {
        State::Charging
    } else if any("Discharging") {
        State::Discharging
    } else if states.iter().all(|s| s == "Full") {
        State::Full
    } else {
        State::Idle
    };
    // With a single battery the kernel's own figure is the most accurate.
    let percent = if percents.len() > 1 && full > 0.0 {
        now / full * 100.0
    } else {
        percents.iter().sum::<f64>() / percents.len() as f64
    };
    let amount = match state {
        State::Discharging => now,
        State::Charging => (full - now).max(0.0),
        _ => 0.0,
    };
    // More than two days means the rate is still settling.
    let minutes = (rate > 0.0 && amount > 0.0)
        .then(|| (amount / rate * 60.0) as u32)
        .filter(|m| *m < 48 * 60);
    Some(Battery {
        percent: percent.round().clamp(0.0, 100.0) as u8,
        state,
        minutes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(name: &str, supplies: &[(&str, &[(&str, &str)])]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("tiriva-battery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (supply, files) in supplies {
            let dir = root.join("sys/class/power_supply").join(supply);
            std::fs::create_dir_all(&dir).unwrap();
            for (file, content) in *files {
                std::fs::write(dir.join(file), format!("{content}\n")).unwrap();
            }
        }
        root
    }

    #[test]
    fn a_laptop_on_battery() {
        let bat = [
            ("type", "Battery"),
            ("capacity", "50"),
            ("status", "Discharging"),
            ("charge_now", "2000000"),
            ("charge_full", "4000000"),
            ("current_now", "-1000000"),
        ];
        let mouse = [
            ("type", "Battery"),
            ("scope", "Device"),
            ("capacity", "5"),
            ("status", "Discharging"),
        ];
        let root = computer("one", &[("AC", &[("type", "Mains")]), ("BAT0", &bat), ("hid", &mouse)]);
        let want = Battery {
            percent: 50,
            state: State::Discharging,
            minutes: Some(120),
        };
        assert_eq!(read(&root), Some(want));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn two_batteries_add_up() {
        let bat = |now, status| {
            [
                ("type", "Battery"),
                ("capacity", "0"),
                ("status", status),
                ("energy_now", now),
                ("energy_full", "100"),
            ]
        };
        let root = computer(
            "two",
            &[("BAT0", &bat("100", "Full")), ("BAT1", &bat("20", "Charging"))],
        );
        assert_eq!(
            read(&root),
            Some(Battery {
                percent: 60,
                state: State::Charging,
                minutes: None
            })
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_desktop_computer_has_none() {
        assert_eq!(read(&computer("none", &[("AC", &[("type", "Mains")])])), None);
        assert_eq!(read(Path::new("/nowhere")), None);
    }
}
