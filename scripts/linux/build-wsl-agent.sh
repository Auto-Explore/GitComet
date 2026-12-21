#!/bin/sh
set -eu

# Local builds can only bundle a helper for the distribution's architecture.
test "$(uname -m)" = "$2" || exit 1

# Non-interactive WSL shells do not source the Rust installer's profile entry.
export PATH="$HOME/.cargo/bin:$PATH"
profile=$1
target=target/wsl-agent-build
cargo build --locked --profile "$profile" --target-dir "$target" -p gitcomet-agent
strip -o "$target/$profile/agent" "$target/$profile/gitcomet-agent"
