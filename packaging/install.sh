#!/bin/sh
# Copies what was built, and the session, to a folder. Every package uses it.
#
#     packaging/install.sh FOLDER [BUILT]
set -e
root=${1:?the folder to install to}
cd "$(dirname "$0")/.."
built=${2:-target/release}
share=$root/usr/share

for name in desktop files terminal status finder notepad calculator; do
    install -D "$built/tiriva-$name" "$root/usr/bin/tiriva-$name"
done
install -D packaging/session/tiriva-session "$root/usr/bin/tiriva-session"
install -D -t "$share/tiriva" packaging/session/start packaging/session/lock
install -D -m 644 -t "$share/tiriva" packaging/session/foot.ini
install -D -m 644 -t "$share/tiriva/labwc" packaging/session/labwc/rc.xml
install -D -m 644 -t "$share/wayland-sessions" packaging/session/tiriva.desktop
# The sample app does not save its tasks, so it only goes in as an example.
for app in apps/*.json; do
    case $app in
    */tasks.json) ;;
    *) install -D -m 644 -t "$share/tiriva/apps" "$app" ;;
    esac
done
install -D -m 644 -t "$share/doc/tiriva/examples" apps/tasks.json apps/tasks.py
install -D -m 644 -t "$share/doc/tiriva" README.md
