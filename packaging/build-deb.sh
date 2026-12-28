#!/bin/sh
# Builds a package for Ubuntu 24.04 and the systems based on it, such as
# Zorin OS 18. Leaves it in target/.
set -e
cd "$(dirname "$0")/.."
umask 022
cargo build --release --locked

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
arch=$(dpkg --print-architecture)
# Programs only run on a libc as new as the newest function they use.
libc=$(objdump -T target/release/tiriva-desktop | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1)
root=target/deb
rm -rf "$root"

packaging/install.sh "$PWD/$root"
install -D -m 644 -t "$root/usr/share/doc/tiriva" packaging/copyright

mkdir "$root/DEBIAN"
cat >"$root/DEBIAN/control" <<CONTROL
Package: tiriva
Version: $version
Architecture: $arch
Maintainer: Jeferson Mombach de Sousa <14000381+jefersonmombach@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= ${libc#GLIBC_}), labwc, foot, dbus-bin
Recommends: swaylock, swayidle, network-manager, wireplumber, pulseaudio-utils, brightnessctl, udisks2, fonts-dejavu-core, xdg-utils
Section: x11
Priority: optional
Homepage: https://github.com/jefersonmombach/tiriva
Description: lightweight text-mode desktop
 Floating windows, menu and taskbar in a terminal, with a file manager, a
 terminal, and network, volume and battery indicators. Runs inside any
 terminal, or as a session of its own from the login screen.
CONTROL

dpkg-deb --root-owner-group --build "$root" "target/tiriva_${version}_$arch.deb"
