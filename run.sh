#!/bin/sh
# Builds and opens the desktop with the apps in this folder.
set -e
cd "$(dirname "$0")"
cargo build --release
export PATH="$PWD/target/release:$PWD/packaging/session:$PATH" TIRIVA_APPS="$PWD/apps"
# From a text console, it opens as a session.
export TIRIVA_SHARE="$PWD/packaging/session"
exec tiriva-desktop
