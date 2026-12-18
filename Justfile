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
    deps=$(nix build --no-link --print-out-paths .#majjit-nvim.testEnv) && \
      env -i PATH="$deps/bin:$PATH" HOME="$HOME" nvim --clean -i NONE --headless --cmd "set rtp^=$PWD packpath^=$deps" -l crates/majjit-nvim/tests/plugin.lua target/debug && \
      for spec in crates/majjit-nvim/tests/difftastic/*_spec.lua; do \
        env -i PATH="$deps/bin:$PATH" HOME="$HOME" nvim --clean -i NONE --headless --cmd "set rtp^=$PWD packpath^=$deps" -l crates/majjit-nvim/tests/difftastic/minimal_init.lua "$spec" || exit 1; \
      done
