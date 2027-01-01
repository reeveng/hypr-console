#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

# A missing diagnostic can make both sides of the baseline audit look clean.
# Compile these fixtures even when only the APIs they exercise have changed.
rules=(
    -p explicit018_allow_with_reason
    -p explicit105_no_blocking_in_handler
    -p explicit111_undeclared_service
    -p explicit112_blocking_scope
    -p explicit143_caller_storage
    -p explicit144_hidden_scratch
    -p explicit145_portable_contracts
)
base=$(git rev-parse --verify --end-of-options "${1:-HEAD}^{commit}")
tracked=$(git diff --relative --name-only --no-renames "$base" -- 'explicit*/*')
new=$(git ls-files --others --exclude-standard -- 'explicit*/*')
changed=$(printf '%s\n' "$tracked" "$new" | cut -d/ -f1 | sort -u)
while IFS= read -r rule; do
    if [[ $rule == explicit* && -f $rule/Cargo.toml ]]; then
        rules+=(-p "$rule")
    fi
done <<< "$changed"

cargo test --locked --manifest-path migration-collector/Cargo.toml --bin batch
cargo test --locked --lib --no-fail-fast "${rules[@]}"
