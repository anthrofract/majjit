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
      return contents(api.nvim_win_get_buf(win)), win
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
vim.wo.number = true
vim.wo.relativenumber = true
vim.wo.winfixbuf = true
local ok = pcall(majjit.open)
vim.wo.winfixbuf = false
assert(not ok and api.nvim_get_current_buf() == previous)
for _, buf in ipairs(api.nvim_list_bufs()) do
  assert(vim.bo[buf].filetype ~= "majjit")
end

local log = open()
assert(#api.nvim_list_wins() == 1 and not vim.bo.modifiable)
assert(not vim.wo.number and not vim.wo.relativenumber)
local function check_highlight(first, last)
  local marks = api.nvim_buf_get_extmarks(log, -1, 0, -1, { details = true })
  local found = 0
  for _, mark in ipairs(marks) do
    local highlight = mark[4]
    if highlight.hl_group == "CursorLine" then
      found = found + 1
      assert(mark[2] == first - 1 and highlight.end_row == last and highlight.hl_eol)
    end
  end
  assert(found == 1)
end
check_highlight(1, 3)
local group = api.nvim_buf_get_extmarks(log, api.nvim_get_namespaces().majjit, 0, -1, { details = true })[1][4].hl_group
vim.cmd.colorscheme("default")
assert(next(api.nvim_get_hl(0, { name = group })))
key("j")
assert(api.nvim_get_current_line():find("modified a file"))
api.nvim_exec_autocmds("CursorMoved", { buffer = log })
check_highlight(4, 4)
key("<Up>")
assert(vim.fn.line(".") == 1)
api.nvim_win_set_cursor(0, { 2, 0 })
api.nvim_exec_autocmds("CursorMoved", { buffer = log })
check_highlight(1, 3)
key("<Down>")
assert(api.nvim_get_current_line():find("modified a file"))
key("k")
assert(vim.fn.line(".") == 1)
key("2j")
assert(vim.fn.getline(vim.fn.line(".") + 1):find("First change"))
key("99k")
assert(vim.fn.line(".") == 1)
api.nvim_win_set_cursor(0, { 2, 0 })
key("<Tab>")
assert(not contents():find("modified a file"))
check_highlight(1, 2)
key("j")
assert(vim.fn.getline(vim.fn.line(".") + 1):find("First change"))
key("k")
vim.o.columns = 120
key("?")
local wide, float = panel()
local help = vim.split(wide, "\n", { plain = true })
assert(help[1]:find("Commands") == 2)
assert(help[1]:find("Navigation") == 44 and help[1]:find("General") == 86)
assert(help[2]:find("N Next") == 23)
assert(help[2]:find("Tab         Toggle folding", 1, true) == 44)
assert(help[2]:find("Bksp Refresh log tree", 1, true) == 86)
assert(help[3]:find("Ctrl-d/PgDn Move down page", 1, true) == 44)
assert(help[4]:find("Ctrl-u/PgUp Move up page", 1, true) == 44)
assert(help[#help] == "" and help[#help - 1]:find("n New"))
vim.o.columns = 45
api.nvim_exec_autocmds("VimResized", {})
assert(api.nvim_win_get_width(float) == api.nvim_win_get_width(0))
assert(panel():find(" Navigation\n Tab         Toggle folding", 1, true))
assert(panel():find(" General\n Bksp Refresh log tree", 1, true))
vim.o.columns = 120
api.nvim_exec_autocmds("WinResized", {})
assert(api.nvim_win_get_width(float) == api.nvim_win_get_width(0))
assert(panel() == wide)
key("<Esc>gp")
assert(panel():find("Git push") and panel():sub(-1) == "\n")
key("<Esc>q")
assert(panel() == "" and api.nvim_get_current_buf() == previous and not api.nvim_buf_is_valid(log))
assert(vim.wo.number and vim.wo.relativenumber)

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
key("//")
wait(function()
  return prompt ~= nil
end)
-- A hidden picker may answer after its replacement has opened
local hidden = prompt
prompt = nil
key("/")
assert(panel():find("/ Target", 1, true))
key("/")
wait(function()
  return prompt ~= nil
end)
hidden.answer(hidden.items[1], 1)
respond("Select", "zzzzzzzz")
wait(function()
  return api.nvim_get_current_line():find("root()", 1, true)
end)
key("@")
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
