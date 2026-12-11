#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 3 || $(uname -s) != Darwin ]]; then
    echo "Usage on macOS: $0 ENGINE NATIVE_RUNTIME_DIRECTORY OUTPUT_DIRECTORY" >&2
    exit 2
fi

engine=$1
runtime=$2
output=$3
here=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo=$(cd -- "$here/../.." && pwd)
arch=${DELPHISCRIBE_MAC_ARCH:-$(uname -m)}
case "$arch" in
    arm64 | x86_64) ;;
    *) echo "Unsupported macOS architecture: $arch" >&2; exit 2 ;;
esac

if [[ ! -x "$engine" || ! -f "$runtime/libtranscribe.dylib" ]]; then
    echo "Provide an executable decoder and the extracted macOS dylib runtime." >&2
    exit 2
fi
xcrun lipo "$engine" -verify_arch "$arch"

mkdir -p -- "$output"
output=$(cd -- "$output" && pwd)
name="DelphiScribe-macos-$arch.zip"
for destination in DelphiScribe.app "$name" "$name.sha256"; do
    if [[ -e "$output/$destination" ]]; then
        echo "Output already exists: $output/$destination" >&2
        exit 2
    fi
done

scratch=$(mktemp -d "$output/.delphiscribe.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
app="$scratch/DelphiScribe.app"
contents="$app/Contents"
mkdir -p -- "$contents/MacOS" "$contents/Frameworks" "$contents/Resources/Notices"

install -m 0755 "$engine" "$contents/MacOS/delphiscribe-engine"
for dylib in "$runtime"/*.dylib; do
    xcrun lipo "$dylib" -verify_arch "$arch"
    install -m 0755 "$dylib" "$contents/Frameworks/$(basename -- "$dylib")"
done
if [[ -d "$runtime/licenses" ]]; then
    cp -R -- "$runtime/licenses" "$contents/Resources/Notices/transcribe-cpp"
fi
if [[ -f "$runtime/contract.json" ]]; then
    install -m 0644 "$runtime/contract.json" "$contents/Resources/Notices/transcribe-contract.json"
fi
if [[ -f "$runtime/LICENSE" ]]; then
    install -m 0644 "$runtime/LICENSE" "$contents/Resources/Notices/transcribe-LICENSE"
fi
install -m 0644 "$repo/assets/README.md" "$contents/Resources/Notices/cabin-call.md"
install -m 0644 "$repo/assets/cabin-call-start.wav" "$repo/assets/cabin-call-stop.wav" "$contents/Resources/"
install -m 0644 "$repo/assets/brand/delphiscribe-status.png" "$contents/Resources/"
install -m 0644 "$here/Info.plist" "$contents/Info.plist"
install -m 0644 "$repo/platforms/live-english.json" "$contents/Resources/"

xcrun --sdk macosx swiftc -parse-as-library -swift-version 5 -O \
    -target "$arch-apple-macos13.0" \
    -framework AppKit -framework AVFoundation -framework ApplicationServices -framework Carbon -framework QuartzCore \
    "$here"/*.swift -o "$contents/MacOS/DelphiScribe"

decoder="$contents/MacOS/delphiscribe-engine"
if ! otool -l "$decoder" | grep -F '@loader_path/../Frameworks' >/dev/null; then
    install_name_tool -add_rpath '@loader_path/../Frameworks' "$decoder"
fi
while IFS= read -r dependency; do
    linked=$(basename -- "$dependency")
    if [[ -f "$contents/Frameworks/$linked" && "$dependency" != "@rpath/$linked" ]]; then
        install_name_tool -change "$dependency" "@rpath/$linked" "$decoder"
    fi
done < <(otool -L "$decoder" | awk 'NR > 1 {print $1}')

iconset="$scratch/DelphiScribe.iconset"
mkdir -p -- "$iconset"
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$repo/assets/brand/delphiscribe.png" --out "$iconset/icon_${size}x${size}.png" >/dev/null
    retina=$((size * 2))
    sips -z "$retina" "$retina" "$repo/assets/brand/delphiscribe.png" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$contents/Resources/DelphiScribe.icns"
install -m 0644 "$repo/docs/macos.html" "$contents/Resources/Getting Started.html"
install -m 0644 "$repo/docs/desktop.css" "$contents/Resources/"

# Ad-hoc signatures support local testing. Distributable signing and notarization
# can be applied by a release owner without putting secrets in this repository.
for dylib in "$contents/Frameworks/"*.dylib; do codesign --force --sign - "$dylib"; done
codesign --force --sign - "$decoder"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
ditto -c -k --sequesterRsrc --keepParent "$app" "$scratch/$name"
(
    cd -- "$scratch"
    shasum -a 256 "$name" > "$name.sha256"
)
mv -- "$app" "$scratch/$name" "$scratch/$name.sha256" "$output/"
