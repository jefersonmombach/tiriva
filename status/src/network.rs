//! Network state, read from the kernel, and Wi-Fi control through NetworkManager.

use crate::command::run;
use std::collections::HashSet;
use std::fs::read_to_string;
use std::path::Path;
use tiriva_kit::i18n::tr;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Link {
    #[default]
    Offline,
    Wired,
    /// Signal strength, if known.
    Wifi(Option<u8>),
}

/// The interface carrying the default route. Cheap: only reads kernel files.
/// `root` is `/`, except in tests.
pub fn link(root: &Path) -> (String, Link) {
    let Some(route) = default_route(root) else {
        return (String::new(), Link::Offline);
    };
    let net = root.join("sys/class/net");
    let physical = |i: &str| net.join(i).join("device").exists();
    let up = |i: &str| read_to_string(net.join(i).join("operstate")).is_ok_and(|s| s.trim() == "up");
    // A VPN takes over the route: show what is underneath it.
    let below = || {
        let names = std::fs::read_dir(&net)
            .ok()?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned());
        let mut names: Vec<String> = names.filter(|i| physical(i) && up(i)).collect();
        names.sort();
        names.into_iter().next()
    };
    let iface = if physical(&route) {
        route
    } else {
        below().unwrap_or(route)
    };
    let link = if is_wifi(&net.join(&iface)) {
        Link::Wifi(signal(root, &iface))
    } else {
        Link::Wired
    };
    (iface, link)
}

fn is_wifi(iface: &Path) -> bool {
    ["wireless", "phy80211"].iter().any(|d| iface.join(d).exists())
}

/// Whether the computer has a Wi-Fi adapter.
pub fn has_wifi(root: &Path) -> bool {
    let all = std::fs::read_dir(root.join("sys/class/net"))
        .into_iter()
        .flatten()
        .flatten();
    all.into_iter().any(|e| is_wifi(&e.path()))
}

fn default_route(root: &Path) -> Option<String> {
    let v4 = read_to_string(root.join("proc/net/route")).unwrap_or_default();
    let found = v4.lines().skip(1).map(|l| l.split_whitespace().collect::<Vec<_>>());
    let found = found.filter(|f| f.len() > 7 && f[1] == "00000000" && f[7] == "00000000");
    if let Some(best) = found.min_by_key(|f| f[6].parse::<u32>().unwrap_or(u32::MAX)) {
        return Some(best[0].into());
    }
    let v6 = read_to_string(root.join("proc/net/ipv6_route")).unwrap_or_default();
    let mut routes = v6.lines().map(|l| l.split_whitespace().collect::<Vec<_>>());
    let zeros = "0".repeat(32);
    routes
        .find(|f| f.len() > 9 && f[0] == zeros && f[1] == "00" && f[9] != "lo")
        .map(|f| f[9].into())
}

/// `wlan0: 0000   54.  -56.  -256 ...`: the quality goes up to 70.
fn signal(root: &Path, iface: &str) -> Option<u8> {
    let all = read_to_string(root.join("proc/net/wireless")).ok()?;
    let line = all
        .lines()
        .find_map(|l| l.trim_start().strip_prefix(iface)?.strip_prefix(':'))?;
    let quality: f32 = line.split_whitespace().nth(1)?.trim_end_matches('.').parse().ok()?;
    Some((quality / 70.0 * 100.0).clamp(0.0, 100.0) as u8)
}

/// This computer's address on the network. Nothing is sent.
pub fn address() -> Option<String> {
    let probe = |bind: &str, to: &str| {
        let s = std::net::UdpSocket::bind(bind).ok()?;
        s.connect(to).ok()?;
        s.local_addr().ok().map(|a| a.ip().to_string())
    };
    // Addresses reserved for documentation: only the route to them matters.
    probe("0.0.0.0:0", "192.0.2.1:9").or_else(|| probe("[::]:0", "[2001:db8::1]:9"))
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Wifi {
    pub enabled: bool,
    /// Strongest first, the current one on top.
    pub networks: Vec<Network>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Network {
    pub ssid: String,
    pub strength: u8,
    pub in_use: bool,
    pub saved: bool,
    pub security: Security,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Security {
    Open,
    Password,
    /// Company networks, with a user name.
    Enterprise,
}

/// Splits a line of `nmcli -t`, where a `:` in a value comes as `\:`.
fn fields(line: &str) -> Vec<String> {
    let (mut out, mut chars) = (vec![String::new()], line.chars());
    while let Some(c) = chars.next() {
        match c {
            ':' => out.push(String::new()),
            '\\' => out.last_mut().unwrap().extend(chars.next()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

fn parse_networks(list: &str, saved: &HashSet<String>) -> Vec<Network> {
    let mut out: Vec<Network> = vec![];
    for f in list.lines().map(fields).filter(|f| f.len() == 4 && !f[3].is_empty()) {
        let security = match f[2].as_str() {
            "" | "--" => Security::Open,
            s if s.contains("802.1X") => Security::Enterprise,
            _ => Security::Password,
        };
        let new = Network {
            ssid: f[3].clone(),
            strength: f[1].parse().unwrap_or(0),
            in_use: f[0] == "*",
            saved: saved.contains(&f[3]),
            security,
        };
        // The same network often has several access points.
        match out.iter_mut().find(|n| n.ssid == new.ssid) {
            Some(n) => {
                n.in_use |= new.in_use;
                n.strength = n.strength.max(new.strength);
            }
            None => out.push(new),
        }
    }
    out.sort_by_key(|n| (!n.in_use, std::cmp::Reverse(n.strength)));
    out
}

fn nmcli(args: &[&str], input: Option<&str>) -> Result<String, String> {
    run("nmcli", args, input)
}

/// The networks in reach. A scan takes a few seconds; without one, these are
/// the networks found by the last.
pub fn wifi(scan: bool) -> Result<Wifi, String> {
    let enabled = nmcli(&["radio", "wifi"], None)?.trim() == "enabled";
    if !enabled {
        return Ok(Wifi::default());
    }
    let connections = nmcli(&["-t", "-f", "TYPE,NAME", "connection", "show"], None)?;
    let connections = connections
        .lines()
        .map(fields)
        .filter(|f| f.len() == 2 && f[0] == "802-11-wireless");
    let saved = connections.map(|f| f[1].clone()).collect();
    let columns = "IN-USE,SIGNAL,SECURITY,SSID";
    let list = |rescan| {
        nmcli(
            &["-t", "-f", columns, "device", "wifi", "list", "--rescan", rescan],
            None,
        )
    };
    // NetworkManager refuses scans too close to each other.
    let list = if scan {
        list("yes").or_else(|_| list("no"))
    } else {
        list("no")
    }?;
    Ok(Wifi {
        enabled,
        networks: parse_networks(&list, &saved),
    })
}

pub fn set_wifi(on: bool) -> Result<(), String> {
    nmcli(&["radio", "wifi", if on { "on" } else { "off" }], None).map(|_| ())
}

/// Removes the Wi-Fi connections with this name. Goes by their identifiers, as
/// a VPN may have the same name.
fn forget(ssid: &str) {
    let all = nmcli(&["-t", "-f", "TYPE,NAME,UUID", "connection", "show"], None).unwrap_or_default();
    for f in all
        .lines()
        .map(fields)
        .filter(|f| f.len() == 3 && f[0] == "802-11-wireless" && f[1] == ssid)
    {
        let _ = nmcli(&["connection", "delete", "uuid", &f[2]], None);
    }
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    BadPassword,
    Other(String),
}

/// Joins a network. Waits until it works or fails.
pub fn connect(network: &Network, password: Option<&str>) -> Result<(), Failure> {
    let ssid = network.ssid.as_str();
    let done = match password {
        // With --ask the password is read from stdin: as an argument, every
        // user of the computer could see it.
        Some(p) => nmcli(&["--wait", "45", "--ask", "device", "wifi", "connect", ssid], Some(p)),
        None if network.saved => nmcli(&["--wait", "45", "connection", "up", "id", ssid], None),
        None => nmcli(&["--wait", "45", "device", "wifi", "connect", ssid], None),
    };
    done.map(|_| ()).map_err(|e| {
        if !network.saved {
            // NetworkManager keeps the attempt, wrong password and all.
            forget(ssid);
        }
        let secret = ["Secrets were required", ".psk", "wep-key"]
            .iter()
            .any(|s| e.contains(s));
        if secret && network.security == Security::Password {
            Failure::BadPassword
        } else if network.security == Security::Enterprise {
            Failure::Other(tr("Set this company network up in NetworkManager first").into())
        } else {
            Failure::Other(e)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const HEADER: &str = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\n";

    fn computer(name: &str, routes: &str, wifi: bool) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("tiriva-net-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("proc/net")).unwrap();
        fs::write(root.join("proc/net/route"), format!("{HEADER}{routes}")).unwrap();
        let iface = root.join("sys/class/net/net0");
        fs::create_dir_all(iface.join("device")).unwrap();
        fs::write(iface.join("operstate"), "up\n").unwrap();
        fs::create_dir_all(root.join("sys/class/net/tun0")).unwrap();
        if wifi {
            fs::create_dir(iface.join("wireless")).unwrap();
            let text = "Inter-| sta-|\n face | tus |\n  net0: 0000   35.  -75.  -256        0      0\n";
            fs::write(root.join("proc/net/wireless"), text).unwrap();
        }
        root
    }

    #[test]
    fn link_kinds() {
        let route = "net0\t00000000\t010200C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\n";
        let vpn = "tun0\t00000000\t00000000\t0001\t0\t0\t50\t00000000\t0\t0\t0\n";
        let local = "net0\t000200C0\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0\n";
        for (name, routes, wifi, want) in [
            ("wired", route.to_string(), false, Link::Wired),
            ("wifi", route.to_string(), true, Link::Wifi(Some(50))),
            ("vpn", format!("{route}{vpn}"), true, Link::Wifi(Some(50))),
            ("offline", local.to_string(), true, Link::Offline),
        ] {
            let root = computer(name, &routes, wifi);
            assert_eq!(link(&root).1, want, "{name}");
            assert_eq!(has_wifi(&root), wifi, "{name}");
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn network_list() {
        let list = " :60:WPA2:Home\n*:40:WPA2:Home\n :90::Caf\\: free\n :70:WPA2 802.1X:Work\n :99:WPA2:\n";
        let nets = parse_networks(list, &HashSet::from(["Home".to_string()]));
        let short: Vec<_> = nets
            .iter()
            .map(|n| (n.ssid.as_str(), n.strength, n.in_use, n.saved))
            .collect();
        let want = [
            ("Home", 60, true, true),
            ("Caf: free", 90, false, false),
            ("Work", 70, false, false),
        ];
        assert_eq!(short, want);
        assert_eq!(
            (nets[1].security, nets[2].security),
            (Security::Open, Security::Enterprise)
        );
    }
}
