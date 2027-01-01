#!/usr/bin/env bash
# Deletes what Micropop has saved on this Mac, so that it starts like new. Asks first.
set -euo pipefail

folder="$HOME/Library/Application Support/Micropop"
service=com.ostapchen.micropop

if pgrep -x micropop >/dev/null; then
    echo "reset.sh: Micropop is running; quit it and run this again" >&2
    exit 1
fi

echo "This deletes, for good:"
echo "  - History and settings, in $folder"
echo "  - the API keys saved in the Keychain"
read -r -p "Type yes to go on: " answer
if [[ $answer != yes ]]; then
    echo "Nothing was deleted."
    exit 1
fi

rm -rf "$folder"
# Each call deletes one key, and fails once there is none.
while security delete-generic-password -s "$service" >/dev/null 2>&1; do :; done
if security find-generic-password -s "$service" >/dev/null 2>&1; then
    echo "reset.sh: a saved key could not be deleted; remove $service in Keychain Access" >&2
    exit 1
fi
echo "Done. Micropop starts like new."
