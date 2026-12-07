#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C
umask 022

if [[ $# -ne 3 ]]; then
    echo "Usage: $0 STAGE VERSION OUTPUT_DIRECTORY" >&2
    exit 2
fi
stage=$(realpath -e -- "$1")
version=$2
output=$3
if [[ ! $version =~ ^[0-9][0-9A-Za-z.+~]*$ || ! -x "$stage/usr/bin/delphiscribe" || ! -x "$stage/usr/lib/delphiscribe/delphiscribe" ]]; then
    echo 'Expected a staged DelphiScribe executable and a valid package version.' >&2
    exit 2
fi

# Record the highest symbol version instead of assuming the build host's libc.
glibc_min=$(
    find "$stage/usr/lib/delphiscribe" -type f \
        \( -name 'delphiscribe' -o -name 'llama-server' -o -name '*.so*' \) \
        -exec readelf --version-info {} + |
        awk '{ for (i = 1; i < NF; i++) if ($i == "Name:" && $(i+1) ~ /^GLIBC_[0-9]/) print substr($(i+1), 7) }' |
        sort -V | tail -n 1
)
if [[ -z $glibc_min ]]; then
    echo 'Could not determine the minimum glibc version from the staged ELF binaries.' >&2
    exit 1
fi

mkdir -p -- "$output"
work=$(mktemp -d "$output/.delphiscribe-deb.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
package="$work/package"
mkdir -p -- "$package/DEBIAN"
cp -a -- "$stage/usr" "$package/"
installed_size=$(du -sk --apparent-size "$package/usr" | cut -f1)
cat > "$package/DEBIAN/control" <<EOF
Package: delphiscribe
Version: $version
Architecture: amd64
Maintainer: DelphiScribe <trevor-orbit-sling@users.noreply.github.com>
Section: sound
Priority: optional
Installed-Size: $installed_size
Depends: bash, libc6 (>= $glibc_min), libgcc-s1, libstdc++6, libgomp1, libssl3t64 | libssl3, libegl1, libwayland-client0, libxkbcommon0, libglib2.0-bin, pulseaudio-utils, ca-certificates, curl
Suggests: gnome-shell, libvulkan1, jq
Homepage: https://github.com/trevor-orbit-sling/delphiscribe
Description: Local-first desktop dictation
 DelphiScribe transcribes speech locally and provides live dictation and a
 window recording indicator on GNOME Wayland. Speech models are downloaded
 separately.
EOF

name="delphiscribe_${version}_amd64.deb"
dpkg-deb --root-owner-group --build "$package" "$work/$name"
mv -f -- "$work/$name" "$output/$name"
