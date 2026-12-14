# Majjit

A Rust TUI to manipulate the [Jujutsu](https://github.com/jj-vcs/jj) DAG.

Inspired by the great UX of [Magit](https://magit.vc/).

Once you run the program you can press `?` to show the help info. Most of the commands you can see by running `jj help` in the terminal are implemented.

## Screenshots

### Help menu

![](media/screenshot1.png)

### Command output

![](media/screenshot2.png)

### Fuzzy matching

![](media/screenshot3.png)

## Features

- Browse the jj log tree with dynamic folding/unfolding of commits and file diffs.
- Multi-key command sequences with transient-menu style help popups. For example type `gpa` to run `jj git push --all`, or `gpt` to run `jj git push --tracked`, or `ss` to squash the selected revision into its parent.
- Output from jj commands is displayed in the bottom panel.
- Fuzzy matching for various features like selecting changes or bookmarks.
- Mouse support: left-click to select, double-click or right-click to toggle folding, and scroll wheel to scroll.
- Live refreshing after jj operations, including ones run outside majjit. To also refresh on file changes, turn on jj's [watchman snapshot trigger](https://docs.jj-vcs.dev/latest/config/#watchman).

## Supported jj commands

- `jj abandon`
- `jj absorb`
- `jj bookmark advance`
- `jj bookmark create`
- `jj bookmark delete`
- `jj bookmark forget`
- `jj bookmark list`
- `jj bookmark move`
- `jj bookmark rename`
- `jj bookmark set`
- `jj bookmark track`
- `jj bookmark untrack`
- `jj commit`
- `jj describe`
- `jj diff`
- `jj duplicate`
- `jj edit`
- `jj evolog`
- `jj file list`
- `jj file show`
- `jj file track`
- `jj file untrack`
- `jj git fetch`
- `jj git push`
- `jj git remote list`
- `jj interdiff`
- `jj metaedit`
- `jj new`
- `jj next`
- `jj parallelize`
- `jj prev`
- `jj rebase`
- `jj redo`
- `jj resolve`
- `jj restore`
- `jj revert`
- `jj show`
- `jj sign`
- `jj simplify-parents`
- `jj split`
- `jj squash`
- `jj status`
- `jj undo`
- `jj unsign`
- `jj workspace add`
- `jj workspace forget`
- `jj workspace list`
- `jj workspace rename`
- `jj workspace update-stale`

Plus a custom command (`C`) to run arbitrary `jj` commands.

## Installation

With cargo: 
```sh
cargo install --git https://github.com/anthrofract/majjit
```

Or run the nix flake:
```sh
nix run github:anthrofract/majjit
```

Or install with the nix flake:

```nix
inputs.majjit.url = "github:anthrofract/majjit";

...

nixpkgs.overlays = [ majjit.overlays.default ];
environment.systemPackages = [ pkgs.majjit ];
```
