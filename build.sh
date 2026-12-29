#!/bin/bash
# ./build.sh          — build / собрать dist/RusTube Music.app
# ./build.sh install  — build and copy to /Applications (for every user of this Mac) / собрать и поставить
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PATH" MACOSX_DEPLOYMENT_TARGET=11.0

cargo build --release

APP="dist/RusTube Music.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/rustube-music "$APP/Contents/MacOS/"
cp Info.plist "$APP/Contents/"
cp assets/AppIcon.icns "$APP/Contents/Resources/"
codesign --force --sign - "$APP"

if [ "${1:-}" = install ]; then
	DEST="/Applications/RusTube Music.app"
	rm -rf "$DEST"
	cp -R "$APP" "$DEST"
	chmod -R a+rX "$DEST"
	echo "Installed: $DEST"
fi
