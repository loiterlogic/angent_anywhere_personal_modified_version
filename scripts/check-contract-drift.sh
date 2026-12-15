#!/usr/bin/env bash
set -euo pipefail
export PATH="$HOME/.cargo/bin:$PATH"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
snapshot() {
  find "$root/contracts/v3" -type f -print0 | sort -z | xargs -0 sha256sum
}
before="$(snapshot)"
cd "$root/rust"
cargo run -q -p aa-contract --bin aa-contract-gen
after="$(snapshot)"
if [ "$before" != "$after" ]; then
  echo "Generated v3 contract artifacts changed. Check in the regenerated files under contracts/v3." >&2
  diff <(printf '%s\n' "$before") <(printf '%s\n' "$after") || true
  exit 1
fi
echo "v3 contract artifacts are up to date."
