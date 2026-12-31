#!/usr/bin/env bash
# Fails if a locked package is vulnerable, withdrawn, too new or not from crates.io.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo deny --locked check advisories sources
python3 -I scripts/test_package_ages.py
python3 -I scripts/package_ages.py
