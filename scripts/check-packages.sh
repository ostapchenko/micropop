#!/usr/bin/env bash
# Fails if a locked package is vulnerable, withdrawn, too new, not from crates.io or under a
# license that does not go with Micropop's.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo deny --locked check advisories licenses sources
python3 -I scripts/test_package_ages.py
python3 -I scripts/package_ages.py
