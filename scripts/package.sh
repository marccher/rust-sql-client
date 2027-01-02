#!/usr/bin/env bash
# Crea l'installer per il sistema su cui gira (macOS, Linux, Windows con Git Bash).
# Il risultato è in dist/. Richiede: cargo install cargo-packager --locked
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v cargo-packager >/dev/null; then
    echo "cargo-packager non trovato: cargo install cargo-packager --locked" >&2
    exit 1
fi

case "$(uname -s)" in
    Darwin)
        cargo packager --release --formats app
        app="dist/Rust SQL Client.app"
        # Firma ad-hoc: su Apple Silicon un'app senza firma valida risulta "danneggiata".
        xattr -cr "$app"
        codesign --force --deep -s - "$app"
        codesign --verify --deep --strict "$app"
        hdiutil create -volname "Rust SQL Client" -srcfolder "$app" -ov -format UDZO \
            "dist/Rust_SQL_Client_$(uname -m).dmg"
        rm -rf "$app"
        ;;
    Linux)
        cargo packager --release --formats deb
        ;;
    MINGW* | MSYS* | CYGWIN*)
        cargo packager --release --formats nsis
        ;;
    *)
        echo "Sistema non supportato: $(uname -s)" >&2
        exit 1
        ;;
esac

ls -1 dist
