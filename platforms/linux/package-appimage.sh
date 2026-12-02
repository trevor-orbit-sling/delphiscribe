#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 3 ]]; then
    printf 'Usage: %s <stage-directory> <version> <output-directory>\n' "$0" >&2
    exit 2
fi

if [[ $(uname -m) != x86_64 || ! "$2" =~ ^[0-9][0-9A-Za-z.+~-]*$ ]]; then
    printf 'AppImage packaging requires an x86-64 host and a valid version.\n' >&2
    exit 2
fi

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)
stage=$(cd -- "$1" && pwd)
version=$2
mkdir -p -- "$3"
output=$(cd -- "$3" && pwd)
basename="DelphiScribe-$version-x86_64.AppImage"
desktop=org.delphiscribe.DelphiScribe.desktop
icon=org.delphiscribe.DelphiScribe.png

if [[ ! -x "$stage/usr/bin/delphiscribe" || ! -f "$stage/usr/share/applications/$desktop" ]]; then
    printf 'The AppImage input must be a DelphiScribe Linux package stage.\n' >&2
    exit 2
fi

scratch=$(mktemp -d "$output/.appimage.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT

download() {
    local url=$1 path=$2 digest=$3
    curl --proto '=https' --tlsv1.2 -fsSL --retry 3 --output "$path" "$url"
    printf '%s  %s\n' "$digest" "$path" | sha256sum --check --status
}

# Both official release assets have fixed GitHub SHA-256 digests.
download https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage \
    "$scratch/appimagetool" ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
download https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64 \
    "$scratch/runtime" 2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d
download https://raw.githubusercontent.com/AppImage/type2-runtime/20251108/LICENSE \
    "$scratch/runtime.LICENSE" aa154fc9070614bbe7921f89db11efd1dba7a1f3a41685958110e2230f9c0ca1
chmod +x "$scratch/appimagetool"

appdir="$scratch/DelphiScribe.AppDir"
mkdir -p -- "$appdir"
cp -a -- "$stage/usr" "$appdir/"
install -Dm644 "$scratch/runtime.LICENSE" "$appdir/usr/share/doc/delphiscribe/AppImage-runtime.LICENSE"
install -m 644 "$stage/usr/share/applications/$desktop" "$appdir/$desktop"
install -m 644 "$root/assets/brand/delphiscribe.png" "$appdir/$icon"
ln -s -- "$icon" "$appdir/.DirIcon"

cat > "$appdir/AppRun" <<'APP_RUN'
#!/usr/bin/env bash
set -euo pipefail

appdir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
export XDG_DATA_DIRS="$appdir/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"

if [[ $# == 0 ]]; then
    set -- settings
fi
exec "$appdir/usr/bin/delphiscribe" "$@"
APP_RUN
chmod 755 "$appdir/AppRun"

# Extraction works on hosted CI runners and development systems without FUSE.
(
    cd -- "$scratch"
    ./appimagetool --appimage-extract > /dev/null
    ARCH=x86_64 ./squashfs-root/AppRun --runtime-file "$scratch/runtime" "$appdir" "$scratch/$basename"
)
chmod 755 "$scratch/$basename"
mv -fT -- "$scratch/$basename" "$output/$basename"
printf '%s\n' "$output/$basename"
