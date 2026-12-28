#!/bin/sh
# Builds the package for Arch Linux and the systems based on it. Leaves it in
# target/. Options go to makepkg: with -i it is installed too.
set -e
if [ "$(id -u)" = 0 ]; then
    echo "Run this as your user, without sudo. It asks for the password if it needs to." >&2
    exit 1
fi
cd "$(dirname "$0")/arch"
target=$(realpath ../..)/target
mkdir -p "$target/arch"
# --syncdeps gets what is missing, and --force replaces a package already built.
PKGDEST=$target BUILDDIR=$target/arch makepkg --syncdeps --force "$@"
