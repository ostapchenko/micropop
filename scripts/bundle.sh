#!/usr/bin/env bash
# Builds and signs target/Micropop.app; with --install, also puts it in /Applications.
# With --ad-hoc, signs without a certificate, as GitHub has none for a release.
set -euo pipefail
cd "$(dirname "$0")/.."

app=target/Micropop.app
installed=/Applications/Micropop.app

install=false
ad_hoc=false
case "${1-}" in
    "") ;;
    --install) install=true ;;
    --ad-hoc) ad_hoc=true ;;
    *)
        echo "usage: scripts/bundle.sh [--install | --ad-hoc]" >&2
        exit 2
        ;;
esac

stop_if_running() {
    if pgrep -x micropop >/dev/null; then
        echo "bundle.sh: Micropop is running; quit it and run this again" >&2
        exit 1
    fi
}

# Puts the installed app back if its replacement did not get there, and removes the copies.
clean_up() {
    if [[ -e $staging/old.app && ! -e $installed ]] && ! mv "$staging/old.app" "$installed"; then
        echo "bundle.sh: the app that was installed is now in $staging" >&2
        return
    fi
    rm -rf "$staging"
}

if $ad_hoc; then
    identity=-
else
    # The certificate's hash, so that its name never appears in any output.
    identity=$(security find-identity -v -p codesigning |
        awk '/^ *[0-9]+\) [0-9A-F]+ "Apple Development/ && !found++ { print $2 }')
fi
if [[ -z $identity ]]; then
    echo "bundle.sh: no valid Apple Development certificate found" >&2
    exit 1
fi
if $install; then
    stop_if_running
fi

scripts/check-packages.sh
MACOSX_DEPLOYMENT_TARGET=26.0 cargo build --release --locked --target-dir target

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp packaging/Info.plist "$app/Contents/Info.plist"
cp packaging/AppIcon.icns "$app/Contents/Resources/AppIcon.icns"
cp target/release/micropop "$app/Contents/MacOS/micropop"
codesign --force --options runtime --entitlements packaging/Micropop.entitlements \
    --sign "$identity" "$app"

if $install; then
    # On the same disk, so that putting the new app in place is only a rename.
    staging=$(mktemp -d /Applications/.Micropop.XXXXXX)
    trap clean_up EXIT
    ditto "$app" "$staging/new.app"
    codesign --verify --strict "$staging/new.app"
    # It may have been opened while this was building.
    stop_if_running
    if [[ -e $installed ]]; then
        mv "$installed" "$staging/old.app"
    fi
    mv "$staging/new.app" "$installed"
fi
