#!/usr/bin/env bash
# Runs the checks that gate CI, in the same form, so that a push does not turn it
# red. Keep this in step with .github/workflows/ci.yml.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo nextest run --workspace --locked --no-tests=pass
cargo test --doc -p bb_king --locked
cargo +1.88 build -p bb_king --locked
cargo deny --locked check

uv sync --locked --quiet
# force-panic lets a test check that a panic becomes an exception.
uv run maturin develop --quiet --locked --features force-panic
uv run ruff check .
uv run ruff format --check .
uv run mypy
uv run python -m mypy.stubtest bb_king
uv run pytest -q
