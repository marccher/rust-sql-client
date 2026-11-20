#!/bin/bash
set -e

# --- CONFIGURAZIONE ---
APP_NAME="Rust SQL Client"                  # Il nome che vedrai nel Finder, Spotlight e Dock
BUNDLE_ID="com.tuonome.clientsql"      # Identificativo univoco dell'app
ICON_PNG="icon.png"                    # Opzionale: metti un PNG 1024x1024 nella root del progetto

# Percorso di destinazione dell'app:
APP_DIR="$HOME/Applications/${APP_NAME}.app" # Cartella Applicazioni utente (nessun permesso admin richiesto)
# APP_DIR="/Applications/${APP_NAME}.app"    # Cartella Applicazioni globale di default (commentata)
# ----------------------

# Legge in automatico il nome del binario e la versione dal Cargo.toml
BIN_NAME=$(grep -m 1 '^name =' Cargo.toml | cut -d '"' -f 2)
VERSION=$(grep -m 1 '^version =' Cargo.toml | cut -d '"' -f 2)

echo "🔨 Compilazione di '$BIN_NAME' (v$VERSION) in modalità release..."
cargo build --release

CONTENTS_DIR="${APP_DIR}/Contents"
MACOS_DIR="${CONTENTS_DIR}/MacOS"
RESOURCES_DIR="${CONTENTS_DIR}/Resources"

echo "📦 Creazione struttura del pacchetto .app in $APP_DIR..."
rm -rf "$APP_DIR"
mkdir -p "$MACOS_DIR"
mkdir -p "$RESOURCES_DIR"

# Copia l'eseguibile compilato
cp "target/release/${BIN_NAME}" "${MACOS_DIR}/${BIN_NAME}"

# Genera l'icona .icns usando i tool nativi di macOS (se esiste icon.png)
ICON_PLIST=""
if [ -f "$ICON_PNG" ]; then
    echo "🎨 Generazione icona macOS (.icns) da $ICON_PNG..."
    ICONSET_DIR="target/release/AppIcon.iconset"
    mkdir -p "$ICONSET_DIR"

    sips -z 16 16     "$ICON_PNG" --out "${ICONSET_DIR}/icon_16x16.png" > /dev/null
    sips -z 32 32     "$ICON_PNG" --out "${ICONSET_DIR}/icon_16x16@2x.png" > /dev/null
    sips -z 32 32     "$ICON_PNG" --out "${ICONSET_DIR}/icon_32x32.png" > /dev/null
    sips -z 64 64     "$ICON_PNG" --out "${ICONSET_DIR}/icon_32x32@2x.png" > /dev/null
    sips -z 128 128   "$ICON_PNG" --out "${ICONSET_DIR}/icon_128x128.png" > /dev/null
    sips -z 256 256   "$ICON_PNG" --out "${ICONSET_DIR}/icon_128x128@2x.png" > /dev/null
    sips -z 256 256   "$ICON_PNG" --out "${ICONSET_DIR}/icon_256x256.png" > /dev/null
    sips -z 512 512   "$ICON_PNG" --out "${ICONSET_DIR}/icon_256x256@2x.png" > /dev/null
    sips -z 512 512   "$ICON_PNG" --out "${ICONSET_DIR}/icon_512x512.png" > /dev/null
    sips -z 1024 1024 "$ICON_PNG" --out "${ICONSET_DIR}/icon_512x512@2x.png" > /dev/null

    iconutil -c icns "$ICONSET_DIR" -o "${RESOURCES_DIR}/AppIcon.icns"
    rm -rf "$ICONSET_DIR"
    ICON_PLIST="<key>CFBundleIconFile</key><string>AppIcon</string>"
fi

# Crea il file Info.plist
cat <<EOF > "${CONTENTS_DIR}/Info.plist"
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://apple.com">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>${BIN_NAME}</string>
    <key>CFBundleIdentifier</key>
    <string>${BUNDLE_ID}</string>
    <key>CFBundleName</key>
    <string>${APP_NAME}</string>
    <key>CFBundleShortVersionString</key>
    <string>${VERSION}</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    ${ICON_PLIST}
</dict>
</plist>
EOF

# Firma locale ad-hoc e rimozione flag di quarantena (utile su Mac aziendali)
xattr -cr "$APP_DIR"
codesign --force --deep --sign - "$APP_DIR"

echo "✅ Fatto! La tua app è installata e pronta in: $APP_DIR"
