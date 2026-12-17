build:
    cargo build --release

check:
    cargo clippy --all-targets --all-features

fmt:
    cargo fmt --all

run *args:
    cargo run --release -- {{args}}

test-nvim:
    cargo build -p majjit-nvim
    env -i PATH="$PATH" HOME="$HOME" nvim --clean -i NONE --headless -l crates/majjit-nvim/tests/plugin.lua target/debug
