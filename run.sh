#!/bin/sh
# Builds and opens the desktop with the apps in this folder.
set -e
cd "$(dirname "$0")"
cargo build --release
export PATH="$PWD/target/release:$PATH" TIRIVA_APPS="$PWD/apps"
exec tiriva-desktop
