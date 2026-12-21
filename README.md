# Majjit

A Rust TUI and Neovim plugin to manipulate the [Jujutsu](https://github.com/jj-vcs/jj) DAG.

Inspired by the great UX of [Magit](https://magit.vc/).

Once you run the program you can press `?` to show the help info. Most of the commands you can see by running `jj help` in the terminal are implemented.

## Neovim plugin

https://github.com/user-attachments/assets/4d437cc5-60d5-449f-8191-60231602de6a

Make sure `jj` and `difft` ([difftastic](https://github.com/Wilfred/difftastic)) are on Neovim's `PATH`.

### Neovim's built-in package manager

On Linux or macOS, install Neovim 0.13+, Git and Rust 1.95+ with Cargo. Add this to your `init.lua`:

```lua
vim.pack.add({
  "https://github.com/MunifTanjim/nui.nvim",
  "https://github.com/anthrofract/majjit",
})

vim.keymap.set("n", "<leader>jj", function()
  require("majjit").open()
end, { desc = "Open Majjit" })
```

Neovim builds Majjit automatically on install and update. Restart Neovim after an update to load the new native library.

### Nixvim

Add `majjit.url = "github:anthrofract/majjit";` to your flake inputs and configure Nixvim:

```nix
programs.nixvim = {
  extraPlugins = [
    inputs.majjit.packages.${pkgs.stdenv.hostPlatform.system}.majjit-nvim
  ];
  keymaps = [
    {
      mode = "n";
      key = "<leader>jj";
      action = "<cmd>lua require('majjit').open()<CR>";
      options.desc = "Open Majjit";
    }
  ];
};
```

### Usage

`:Majjit` or `require("majjit").open()` opens the workspace at Neovim's current directory in the current window. `q` returns to the previous buffer. Leaving the last window displaying Majjit discards the session.

- Move the cursor with normal Neovim motions. Commands act on the change or file under the cursor.
- Press `Tab` to toggle changed files and inline diffs, `Enter` to open the diff viewer, `l` to enter a change, `h` to fold its parent from a file, and `o` to open a file. Historical files open read-only. `:Difft [--inline|--split] [revset]` and `:DifftClose` also open and close the diff viewer directly.
- Press `?` for help. The TUI command keys take precedence over normal mappings in this buffer. `Esc` dismisses the menu or command output. Use `Ctrl-f` and `Ctrl-b` to scroll the panel.
- Prompts use `vim.ui.input` and `vim.ui.select`. Pickers only accept listed choices.
- Interactive commands run in a temporary terminal split. If `jj` uses Neovim as its editor, this opens a nested instance.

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
- If another workspace makes your working copy stale, Majjit updates it automatically on startup, refresh, or the next command that snapshots it.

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

## TUI installation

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
