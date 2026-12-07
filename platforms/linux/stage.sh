#!/usr/bin/env bash
set -euo pipefail
if [[ $# -ne 3 ]]; then
    echo "Usage: $0 RELEASE_BINARY RUNTIME_DIRECTORY STAGE_DIRECTORY" >&2
    exit 2
fi
repo="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)"
binary="$(realpath -- "$1")"
runtime="$(realpath -- "$2")"
dest="$(realpath -m -- "$3")"
uuid=delphiscribe@delphiscribe.local
app=org.delphiscribe.DelphiScribe

if [[ -e "$dest" || ! -x "$binary" || ! -f "$runtime/transcribe/libtranscribe.so" || ! -x "$runtime/llama/llama-server" ]]; then
    echo 'Provide a built DelphiScribe and complete runtime, and choose a new stage directory.' >&2
    exit 1
fi
mkdir -p -- "$(dirname -- "$dest")"
stage="$(mktemp -d "$(dirname -- "$dest")/.delphiscribe-stage.XXXXXXXX")"
trap 'rm -rf -- "$stage"' EXIT
chmod 755 "$stage"
prefix="$stage/usr"
product="$prefix/lib/delphiscribe"
share="$prefix/share/delphiscribe"
install -Dm755 "$binary" "$product/delphiscribe"
install -Dm755 "$repo/platforms/linux/delphiscribe" "$prefix/bin/delphiscribe"

mkdir -p "$product/runtime/llama"
cp -a -- "$runtime/transcribe" "$product/runtime/transcribe"
for file in "$runtime/llama"/{LICENSE,llama-server,libllama-server-impl.so,libllama.so*,libllama-common.so*,libmtmd.so*,libggml*.so*}; do
    cp -a -- "$file" "$product/runtime/llama/"
done

# The native host needs a stable path after Chrome starts a new process.
cat > "$product/browser-host" <<'HOST'
#!/usr/bin/env bash
set -euo pipefail
bin="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../bin" && pwd)"
exec "$bin/delphiscribe" browser-host
HOST
chmod 755 "$product/browser-host"
install -Dm755 "$repo/scripts/install-live-model" "$share/install-live-model"
install -Dm755 "$repo/scripts/install-browser-host" "$share/install-browser-host"
install -Dm644 "$repo/scripts/reload-gnome.js" "$share/reload-gnome.js"
for file in "$repo/chrome/"{manifest.json,profile.mjs,worker.js}; do
    install -Dm644 "$file" "$share/chrome/$(basename -- "$file")"
done

extension="$prefix/share/gnome-shell/extensions/$uuid"
for name in metadata.json extension.js overlay.js wave.js timing.js hotkeys.js editing.js fallback.js chip.js delphiscribe-symbolic.svg; do
    install -Dm644 "$repo/gnome/$uuid/$name" "$extension/$name"
done
(
    cd -- "$extension"
    zip -q -X "$share/$uuid.shell-extension.zip" metadata.json extension.js overlay.js wave.js timing.js hotkeys.js editing.js fallback.js chip.js delphiscribe-symbolic.svg
)

install -Dm644 "$repo/assets/brand/delphiscribe.svg" "$prefix/share/icons/hicolor/scalable/apps/$app.svg"
install -Dm644 "$repo/assets/brand/delphiscribe.png" "$prefix/share/icons/hicolor/512x512/apps/$app.png"
install -Dm644 "$repo/docs/settings.html" "$prefix/share/doc/delphiscribe/settings.html"
install -Dm644 "$repo/docs/linux.md" "$prefix/share/doc/delphiscribe/linux.md"
install -Dm644 "$repo/platforms/linux/README.md" "$prefix/share/doc/delphiscribe/README.md"
install -Dm644 "$repo/assets/README.md" "$prefix/share/doc/delphiscribe/CREDITS.md"
mkdir -p "$prefix/share/applications"
cat > "$prefix/share/applications/$app.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=DelphiScribe
Comment=Local dictation settings
Exec=delphiscribe settings
Icon=$app
Terminal=false
Categories=Utility;Accessibility;
Actions=LearnedWords;History;

[Desktop Action LearnedWords]
Name=Learned words
Exec=delphiscribe settings --words

[Desktop Action History]
Name=History
Exec=delphiscribe settings --history
DESKTOP

install -m644 "$repo/platforms/linux/org.delphiscribe.DelphiScribe.Tray.desktop" \
    "$prefix/share/applications/"

mv -T -- "$stage" "$dest"
