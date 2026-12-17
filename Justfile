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
    deps=$(nix build --no-link --print-out-paths .#majjit-nvim.testEnv) && env -i PATH="$deps/bin:$PATH" HOME="$HOME" nvim --clean -i NONE --headless --cmd "set packpath^=$deps" -l crates/majjit-nvim/tests/plugin.lua target/debug
