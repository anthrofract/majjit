local build = vim
  .system({
    "cargo",
    "build",
    "--release",
    "--locked",
    "-p",
    "majjit-nvim",
    "--target-dir",
    "target",
  }, { text = true })
  :wait()
assert(build.code == 0, build.stderr)

local ext = vim.fn.has("mac") == 1 and "dylib" or "so"
vim.fn.mkdir("lua", "p")
assert(vim.uv.fs_rename("target/release/libmajjit." .. ext, "lua/majjit.so"))
