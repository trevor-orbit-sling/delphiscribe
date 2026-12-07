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

mkdir -p -- "$output"
output=$(realpath -e -- "$output")
work=$(mktemp -d "$output/.delphiscribe-rpm.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

(
    cd "$stage"
    find usr -print0 | sort -z | while IFS= read -r -d '' path; do
        if [[ -d $path && ! -L $path ]]; then
            case "$path" in
                usr/lib/delphiscribe|usr/lib/delphiscribe/*|usr/share/delphiscribe|usr/share/delphiscribe/*|usr/share/doc/delphiscribe|usr/share/doc/delphiscribe/*|usr/share/gnome-shell/extensions/delphiscribe@delphiscribe.local|usr/share/gnome-shell/extensions/delphiscribe@delphiscribe.local/*)
                    printf '%%dir "/%s"\n' "$path"
                    ;;
            esac
        else
            printf '"/%s"\n' "$path"
        fi
    done
) > "$work/files.list"

cat > "$work/delphiscribe.spec" <<EOF
%global debug_package %{nil}
%global __os_install_post %{nil}
%global __provides_exclude_from ^/usr/lib/delphiscribe/.*
%global __requires_exclude ^lib(transcribe|ggml[^.]*|llama[^.]*|mtmd|vulkan)[.]so([.(]|$)

Name: delphiscribe
Version: $version
Release: 1
Summary: Local-first desktop dictation
License: LicenseRef-DelphiScribe
URL: https://github.com/trevor-orbit-sling/delphiscribe
Requires: /usr/bin/bash
Requires: /usr/bin/gio
Requires: ca-certificates
Requires: curl
Requires: pulseaudio-utils
Requires: libEGL.so.1()(64bit)
Requires: libwayland-client.so.0()(64bit)
Requires: libxkbcommon.so.0()(64bit)
Suggests: gnome-shell
Suggests: vulkan-loader
Suggests: jq

%description
DelphiScribe transcribes speech locally and provides live dictation and a
window recording indicator on GNOME Wayland. Speech models are downloaded
separately.

%install
mkdir -p "%{buildroot}"
cp -a -- "\$DELPHISCRIBE_PACKAGE_STAGE/usr" "%{buildroot}/"

%files -f "%{_topdir}/files.list"
%defattr(-,root,root,-)
EOF

DELPHISCRIBE_PACKAGE_STAGE="$stage" rpmbuild -bb --target x86_64 \
    --define "_topdir $work" --define 'source_date_epoch_from_changelog 0' \
    "$work/delphiscribe.spec"
name="delphiscribe-${version}-1.x86_64.rpm"
mv -f -- "$work/RPMS/x86_64/$name" "$output/$name"
