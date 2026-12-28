//! Disks, partitions and network folders: what is mounted, what could be, and
//! how to mount and eject.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tiriva_kit::i18n::tr;

#[derive(Debug, Clone, PartialEq)]
pub struct Drive {
    pub name: String,
    pub device: String,
    /// `None` while it is not mounted.
    pub mount: Option<PathBuf>,
    pub removable: bool,
    /// Free and total bytes. Only the total while it is not mounted.
    pub free: Option<u64>,
    pub total: u64,
}

const NETWORK: &[&str] = &["nfs", "nfs4", "cifs", "smb3", "fuse.sshfs", "fuse.rclone", "davfs"];
const DISK: &[&str] = &[
    "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "ntfs", "vfat", "exfat", "iso9660", "udf", "hfsplus",
];
/// Partitions nobody wants to open: EFI, and those Windows reserves for itself.
const HIDDEN: &[&str] = &[
    "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
    "e3c9e316-0b5c-4db8-817d-f92df00215ae",
];

/// `/media/ana/My\040Disk`: the kernel writes spaces and the like in octal.
fn unescape(s: &str) -> String {
    let (mut out, mut rest) = (vec![], s.as_bytes());
    while let Some((&c, tail)) = rest.split_first() {
        let code = tail.get(..3).and_then(|d| std::str::from_utf8(d).ok());
        match code.and_then(|d| u8::from_str_radix(d, 8).ok()).filter(|_| c == b'\\') {
            Some(byte) => {
                out.push(byte);
                rest = &tail[3..];
            }
            None => {
                out.push(c);
                rest = tail;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Mount points that matter to people, as `(mount, device, is_network)`.
fn parse_mounts(mountinfo: &str) -> Vec<(PathBuf, String, bool)> {
    let mut out: Vec<(PathBuf, String, bool)> = vec![];
    for line in mountinfo.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let mut right = right.split(' ');
        let (Some(kind), Some(device)) = (right.next(), right.next()) else {
            continue;
        };
        let Some(mount) = left.split(' ').nth(4).map(unescape) else {
            continue;
        };
        let device = unescape(device);
        let under = |dirs: &[&str]| dirs.iter().any(|d| Path::new(&mount).starts_with(d));
        let media = under(&["/media", "/run/media", "/mnt"]);
        let network = NETWORK.contains(&kind);
        // Loop devices are mostly snaps, but also disk images opened by hand.
        let disk = device.starts_with("/dev/") && (media || !device.starts_with("/dev/loop")) || kind == "zfs";
        let system = under(&[
            "/boot",
            "/efi",
            "/snap",
            "/etc",
            "/dev",
            "/proc",
            "/sys",
            "/var/lib",
            "/var/snap",
        ]);
        let root = mount == "/"; // always there, whatever it is
        if !(root || disk || network) || system || (under(&["/run"]) && !media) {
            continue;
        }
        let mount = PathBuf::from(mount);
        // The same disk may be mounted in parts: keep the topmost one.
        match out.iter_mut().find(|(_, d, _)| *d == device && kind != "zfs") {
            Some(old) if mount.components().count() < old.0.components().count() => old.0 = mount,
            Some(_) => {}
            None => out.push((mount, device, network)),
        }
    }
    out.sort();
    out
}

/// Partitions that could be mounted, from `lsblk -J -b`.
fn parse_lsblk(json: &str) -> Vec<Drive> {
    fn visit(v: &serde_json::Value, out: &mut Vec<Drive>) {
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let mounted = v["mountpoint"].is_string();
        if DISK.contains(&text("fstype").as_str()) && !mounted && !HIDDEN.contains(&text("parttype").as_str()) {
            out.push(Drive {
                name: text("label"),
                device: text("path"),
                mount: None,
                removable: v["hotplug"].as_bool().unwrap_or(false),
                free: None,
                total: v["size"].as_u64().unwrap_or(0),
            });
        }
        for child in v["children"].as_array().into_iter().flatten() {
            visit(child, out);
        }
    }
    let mut out = vec![];
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(json) {
        for d in v["blockdevices"].as_array().into_iter().flatten() {
            visit(d, &mut out);
        }
    }
    out
}

/// Names given to the disks, by device.
fn labels(root: &Path) -> HashMap<PathBuf, String> {
    let all = fs::read_dir(root.join("dev/disk/by-label"))
        .into_iter()
        .flatten()
        .flatten();
    all.filter_map(|e| {
        let name = e.file_name().to_string_lossy().replace("\\x20", " ");
        fs::canonicalize(e.path()).ok().map(|device| (device, name))
    })
    .collect()
}

/// Whether the device is on USB, or on a drive with removable media.
fn is_removable(root: &Path, device: &Path) -> bool {
    let Some(name) = device.file_name() else { return false };
    let Ok(real) = fs::canonicalize(root.join("sys/class/block").join(name)) else {
        return false;
    };
    let flag = |dir: &Path| fs::read_to_string(dir.join("removable")).is_ok_and(|s| s.trim() == "1");
    real.to_string_lossy().contains("/usb") || flag(&real) || real.parent().is_some_and(flag)
}

/// Changes whenever a disk comes, goes, is mounted or unmounted. Cheap to read.
pub fn fingerprint(root: &Path) -> (String, String) {
    let read = |p: &str| fs::read_to_string(root.join(p)).unwrap_or_default();
    (read("proc/self/mountinfo"), read("proc/partitions"))
}

/// Free space of the disk this folder is in.
pub fn free_space(p: &Path) -> Option<u64> {
    space(p).map(|(free, _)| free)
}

fn space(p: &Path) -> Option<(u64, u64)> {
    let s = rustix::fs::statvfs(p).ok()?;
    Some((s.f_bavail * s.f_frsize, s.f_blocks * s.f_frsize))
}

/// Every drive, mounted ones first. May wait for a network folder that does not
/// answer, so call it on a thread. `root` is `/`, except in tests.
pub fn list(root: &Path) -> Vec<Drive> {
    let labels = labels(root);
    let mounts = parse_mounts(&fingerprint(root).0);
    let mut out: Vec<Drive> = vec![];
    for (mount, device, network) in mounts {
        let real = fs::canonicalize(&device).unwrap_or_else(|_| device.clone().into());
        let last = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        let name = if mount == Path::new("/") {
            tr("File system").into()
        } else {
            labels
                .get(&real)
                .cloned()
                .or_else(|| last(&mount))
                .unwrap_or_else(|| device.clone())
        };
        let space = space(&mount);
        out.push(Drive {
            name,
            removable: !network && mount != Path::new("/") && is_removable(root, &real),
            mount: Some(mount),
            device,
            free: space.map(|s| s.0),
            total: space.map_or(0, |s| s.1),
        });
    }
    let columns = "PATH,LABEL,FSTYPE,SIZE,MOUNTPOINT,TYPE,PARTTYPE,HOTPLUG";
    let lsblk = Command::new("lsblk")
        .args(["-J", "-b", "-o", columns])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let more = lsblk.map_or(vec![], |o| parse_lsblk(&String::from_utf8_lossy(&o.stdout)));
    for mut d in more {
        if out.iter().any(|m| m.device == d.device) {
            continue;
        }
        if d.name.is_empty() {
            d.name = format!("{} ({})", tr("Disk"), crate::ops::size_label(d.total));
        }
        out.push(d);
    }
    out
}

fn udisks(action: &str, device: &str) -> Result<(), String> {
    let out = Command::new("udisksctl")
        .args([action, "--no-user-interaction", "-b", device])
        .env("LC_ALL", "C.UTF-8") // we read the output
        .stdin(Stdio::null())
        .output()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => tr("this needs the udisks2 package").to_string(),
            _ => tiriva_kit::io_error(&e),
        })?;
    if out.status.success() {
        return Ok(());
    }
    let error = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if error.contains("NotAuthorized") {
        tr("only an administrator can do this").into()
    } else if error.contains("DeviceBusy") || error.contains("target is busy") {
        tr("a program is still using it").into()
    } else {
        // "Error unmounting /dev/sdb1: GDBus.Error:org...: the actual reason"
        error.rsplit(": ").next().unwrap_or(&error).to_string()
    })
}

/// Mounts a drive and says where.
pub fn mount(root: &Path, device: &str) -> Result<PathBuf, String> {
    udisks("mount", device)?;
    let mounts = parse_mounts(&fingerprint(root).0);
    let found = mounts.into_iter().find(|(_, d, _)| d == device).map(|(m, ..)| m);
    found.ok_or_else(|| tr("file or folder not found").to_string())
}

/// Writes what is pending and unmounts, so the drive can be taken out.
pub fn eject(device: &str) -> Result<(), String> {
    udisks("unmount", device)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNTS: &str = "\
22 29 0:21 / /proc rw,relatime - proc proc rw
29 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
90 29 259:1 / /boot/efi rw,relatime shared:50 - vfat /dev/nvme0n1p1 rw
60 29 7:0 / /snap/core22/1 ro,nodev shared:33 - squashfs /dev/loop0 ro
70 29 259:2 /var/x /etc/hosts rw - ext4 /dev/nvme0n1p2 rw
80 29 8:17 / /media/ana/My\\040Disk rw,nosuid shared:60 master:3 - vfat /dev/sdb1 rw
81 29 7:9 / /media/ana/image ro - iso9660 /dev/loop9 ro
95 29 0:60 / /home rw - btrfs /dev/sdc1 rw,subvol=/@home
96 29 0:60 / /data/snapshots/old rw - btrfs /dev/sdc1 rw
99 29 0:70 / /srv/photos rw - nfs4 server:/photos rw
";

    #[test]
    fn mounted_drives() {
        let got: Vec<_> = parse_mounts(MOUNTS)
            .into_iter()
            .map(|(m, d, n)| (m.to_string_lossy().into_owned(), d, n))
            .collect();
        let want = [
            ("/", "/dev/nvme0n1p2", false),
            ("/home", "/dev/sdc1", false),
            ("/media/ana/My Disk", "/dev/sdb1", false),
            ("/media/ana/image", "/dev/loop9", false),
            ("/srv/photos", "server:/photos", true),
        ];
        assert_eq!(got, want.map(|(m, d, n)| (m.to_string(), d.to_string(), n)));
    }

    #[test]
    fn drives_waiting_to_be_mounted() {
        let json = r#"{"blockdevices":[
          {"path":"/dev/sdb","label":null,"fstype":null,"size":99,"mountpoint":null,"parttype":null,"hotplug":true,
           "children":[
            {"path":"/dev/sdb1","label":"STICK","fstype":"exfat","size":32000,"mountpoint":null,"parttype":"0x7","hotplug":true},
            {"path":"/dev/sdb2","label":"EFI","fstype":"vfat","size":10,"mountpoint":null,
             "parttype":"c12a7328-f81f-11d2-ba4b-00a0c93ec93b","hotplug":true},
            {"path":"/dev/sdb3","label":"used","fstype":"ext4","size":10,"mountpoint":"/x","parttype":null,"hotplug":true},
            {"path":"/dev/sdb4","label":null,"fstype":"swap","size":10,"mountpoint":null,"parttype":null,"hotplug":true}]}]}"#;
        let got = parse_lsblk(json);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].name.as_str(), got[0].total, got[0].removable),
            ("STICK", 32000, true)
        );
        assert!(parse_lsblk("not json").is_empty());
    }

    #[test]
    fn escapes() {
        assert_eq!(unescape(r"a\040b\134c"), r"a b\c");
        assert_eq!(unescape(r"end\04"), r"end\04");
    }
}
