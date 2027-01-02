#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
ARCH=${2:-x86_64}  # if first arg is "package" then $2 holds arch
case "$ARCH" in
  x86_64|aarch64) ;;
  *) echo "Unsupported architecture: $ARCH" >&2; exit 1 ;;
esac
TARGET="flowsurface"
PROFILE="release"
RELEASE_DIR="target/$PROFILE"
ARCHIVE_DIR="$RELEASE_DIR/archive"

if [ "$ARCH" = "aarch64" ]; then
  TRIPLE="aarch64-unknown-linux-gnu"
  ARCHIVE_NAME="$TARGET-aarch64-linux.tar.gz"
else
  TRIPLE="x86_64-unknown-linux-gnu"
  ARCHIVE_NAME="$TARGET-x86_64-linux.tar.gz"
fi

ARCHIVE_PATH="$RELEASE_DIR/$ARCHIVE_NAME"
BINARY="target/$TRIPLE/$PROFILE/$TARGET"

build() {
  rustup target add "$TRIPLE"
  cargo build --release --locked --target="$TRIPLE"
}

archive_name() {
  echo $ARCHIVE_NAME
}

archive_path() {
  echo $ARCHIVE_PATH
}

package() {
  build
  rm -rf "$ARCHIVE_DIR"
  mkdir -p "$ARCHIVE_DIR/bin"
  install -Dm755 "$BINARY" -t "$ARCHIVE_DIR/bin"
  if [ -d "assets" ]; then
    cp -r assets "$ARCHIVE_DIR/"
  fi
  install -Dm644 assets/brand/app-icon-256.png \
    "$ARCHIVE_DIR/share/icons/hicolor/256x256/apps/flowdepth.png"
  install -Dm644 assets/brand/app-icon.svg \
    "$ARCHIVE_DIR/share/icons/hicolor/scalable/apps/flowdepth.svg"
  mkdir -p "$ARCHIVE_DIR/share/applications"
  cat > "$ARCHIVE_DIR/share/applications/flowdepth.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=FlowDepth
Comment=See beyond the surface.
Exec=flowsurface
Icon=flowdepth
Terminal=false
Categories=Finance;
EOF
  tar czvf "$ARCHIVE_PATH" -C "$ARCHIVE_DIR" .
  echo "Packaged archive: $ARCHIVE_PATH"
}

case "${1:-}" in
  "package") package;;
  "archive_name") archive_name;;
  "archive_path") archive_path;;
  *)
    echo "available commands: package, archive_name, archive_path"
    ;;
esac