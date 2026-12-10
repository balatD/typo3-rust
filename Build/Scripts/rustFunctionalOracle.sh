#!/usr/bin/env bash

# Runs a functional oracle test (a FunctionalTestCase below crates/*/oracle/) on a real
# TYPO3 instance with SQLite; the test writes the fixture its Rust counterpart reads.
#
# Usage: Build/Scripts/rustFunctionalOracle.sh crates/<crate>/oracle/<Name>OracleTest.php

set -euo pipefail

test_file="${1:?usage: $0 crates/<crate>/oracle/<Name>OracleTest.php}"
root="$(cd "$(dirname "$0")/../.." && pwd)"

cd "$root"
CI=true Build/Scripts/runTests.sh -b docker -s functional -d sqlite "$test_file"
