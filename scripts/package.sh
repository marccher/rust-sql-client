#!/usr/bin/env bash
# Crea l'installer per il sistema su cui gira (macOS, Linux, Windows con Git Bash).
# Il risultato è in dist/. Richiede: cargo install cargo-packager --locked
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v cargo-packager >/dev/null; then
    echo "cargo-packager non trovato: cargo install cargo-packager --locked" >&2
    exit 1
fi

version=$(grep -m1 '^version' Cargo.toml | cut -d '"' -f 2)
name="rust-sql-client_${version}"

case "$(uname -s)" in
    Darwin)
        cargo packager --release --formats app
        app="dist/Rust SQL Client.app"
        # Firma ad-hoc: su Apple Silicon un'app senza firma valida risulta "danneggiata".
        xattr -cr "$app"
        codesign --force --deep -s - "$app"
        codesign --verify --deep --strict "$app"
        # Il dmg contiene l'app e il collegamento ad Applicazioni (si trascina l'una sull'altro).
        stage=$(mktemp -d)
        cp -R "$app" "$stage/"
        ln -s /Applications "$stage/Applications"
        hdiutil create -volname "Rust SQL Client" -srcfolder "$stage" -ov -format UDZO \
            "dist/${name}_macos-$(uname -m).dmg"
        rm -rf "$stage" "$app"
        ;;
    Linux)
        cargo packager --release --formats deb
        mv dist/*.deb "dist/${name}_linux-amd64.deb"
        ;;
    MINGW* | MSYS* | CYGWIN*)
        cargo packager --release --formats nsis
        mv dist/*-setup.exe "dist/${name}_windows-x64-setup.exe"
        ;;
    *)
        echo "Sistema non supportato: $(uname -s)" >&2
        exit 1
        ;;
esac

ls -1 dist
