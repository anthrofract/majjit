local api = vim.api
if arg[1] then
  local suffix = vim.fn.has("mac") == 1 and "dylib" or "so"
  package.cpath = vim.fn.fnamemodify(arg[1], ":p") .. "lib?." .. suffix .. ";" .. package.cpath
end
local majjit = require("majjit")
local home = vim.fn.tempname()
local repo = home .. "/repo"
vim.fn.mkdir(repo, "p")
vim.env.HOME, vim.env.JJ_USER, vim.env.JJ_EMAIL = home, "Test User", "test@example.org"
vim.env.JJ_CONFIG = home .. "/config.toml"
vim.fn.writefile({}, vim.env.JJ_CONFIG)
vim.fn.chdir(repo)

local function jj(...)
  local result = vim.system({ "jj", ... }, { text = true }):wait()
  assert(result.code == 0, result.stderr)
  return vim.trim(result.stdout)
end

local function key(keys)
  api.nvim_feedkeys(vim.keycode(keys), "xt", false)
end

local function contents(buf)
  return table.concat(api.nvim_buf_get_lines(buf or 0, 0, -1, false), "\n")
end

local function panel()
  for _, win in ipairs(api.nvim_list_wins()) do
    if api.nvim_win_get_config(win).relative ~= "" then
      return contents(api.nvim_win_get_buf(win))
    end
  end
  return ""
end

local function wait(condition)
  assert(vim.wait(5000, condition, 10), "Timed out:\n" .. contents() .. "\n" .. panel())
end

local function open()
  majjit.open()
  wait(function()
    return contents():find("First change")
  end)
  return api.nvim_get_current_buf()
end

jj("debug", "init-simple")
vim.fn.writefile({ "old" }, "a file")
jj("describe", "-m", "First change")
jj("new", "-m", "Second change")
vim.fn.writefile({ "new" }, "a file")

local previous = api.nvim_get_current_buf()
vim.wo.winfixbuf = true
local ok = pcall(majjit.open)
vim.wo.winfixbuf = false
assert(not ok and api.nvim_get_current_buf() == previous)
for _, buf in ipairs(api.nvim_list_bufs()) do
  assert(vim.bo[buf].filetype ~= "majjit")
end

local log = open()
assert(#api.nvim_list_wins() == 1 and not vim.bo.modifiable)
local group = api.nvim_buf_get_extmarks(log, -1, 0, -1, { details = true })[1][4].hl_group
vim.cmd.colorscheme("default")
assert(next(api.nvim_get_hl(0, { name = group })))
key("j<Tab>")
assert(not contents():find("modified a file"))
key("?")
assert(panel():find("Commands"))
key("<Esc>gp")
assert(panel():find("Git push"))
key("<Esc>q")
assert(panel() == "" and api.nvim_get_current_buf() == previous and not api.nvim_buf_is_valid(log))

log = open()
assert(contents():find("modified a file"))
local origin = api.nvim_get_current_win()
vim.cmd.split()
local other = api.nvim_get_current_win()
api.nvim_set_current_win(origin)
key("l<Tab>lo")
wait(function()
  return api.nvim_win_get_buf(origin) ~= log
end)
assert(api.nvim_win_get_buf(other) == log)
api.nvim_win_close(other, true)
assert(contents() == "new" and vim.bo.modifiable and vim.fn.expand("%:t") == "a file")
log = open()
vim.fn.search("First change")
key("<Tab>")
wait(function()
  return contents():find("new file a file")
end)
key("lo")
wait(function()
  return not api.nvim_buf_is_valid(log)
end)
assert(contents() == "old" and vim.bo.readonly and not vim.bo.modifiable)

-- Drive the same asynchronous picker interface as a user-provided vim.ui implementation
local prompt
vim.ui.input = function(opts, answer)
  prompt = { title = opts.prompt, answer = answer }
end
vim.ui.select = function(items, opts, answer)
  prompt = { title = opts.prompt, items = items, answer = answer }
end
local function respond(title, value)
  wait(function()
    return prompt ~= nil
  end)
  local current = prompt
  prompt = nil
  assert(current.title:find(title), current.title)
  if current.items and value then
    local index = vim.fn.index(current.items, value) + 1
    assert(index > 0)
    current.answer(value, index)
  else
    current.answer(value)
  end
end

open()
key("bs")
wait(function()
  return panel():find("No matches")
end)
assert(not prompt)
key("bc")
respond("Bookmark create", "topic")
wait(function()
  return contents():find("topic")
end)
key("br")
respond("Bookmark rename from", "topic")
respond("Bookmark to", "renamed")
wait(function()
  return contents():find("renamed")
end)
assert(jj("bookmark", "list"):find("renamed"))
key("bd")
respond("Bookmark delete", nil)
wait(function()
  return panel():find("Cancelled")
end)
assert(jj("bookmark", "list"):find("renamed"))

key("t")
wait(function()
  return panel():find("Working copy changes")
end)
vim.env.JJ_EDITOR = "false"
key("dD")
wait(function()
  return panel():find("exited with code")
end)
assert(vim.bo.filetype == "majjit")
key("<Esc>")
jj("describe", "-m", "External change")
wait(function()
  return contents():find("External change")
end)
key("q")
assert(#api.nvim_list_wins() == 1)

vim.fn.writefile({ "literal" }, "two\nlines")
jj("describe", "-m", "Multiline path")
open()
assert(contents():find("two\\nlines", 1, true))
key("q")

jj("config", "set", "--repo", "snapshot.auto-track", "none()")
vim.fn.mkdir("untracked")
vim.fn.writefile({ "track me" }, "untracked/file")
open()
key("ft")
respond("File track", "untracked/")
wait(function()
  return contents():find("untracked/file")
end)
assert(jj("file", "list"):find("untracked/file"))
key("q")
