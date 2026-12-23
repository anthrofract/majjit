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

local function assert_menu_layout()
  local text, win = panel()
  local widest = 0
  for line in vim.gsplit(text, "\n", { plain = true }) do
    widest = math.max(widest, vim.fn.strdisplaywidth(line))
  end
  local config = api.nvim_win_get_config(win)
  assert(config.width == widest + 1)
  assert(config.col + config.width == api.nvim_win_get_width(0))
end

local function panel_spinner()
  local _, win = panel()
  if not win then
    return nil
  end
  local buf = api.nvim_win_get_buf(win)
  for _, mark in ipairs(api.nvim_buf_get_extmarks(buf, -1, 0, -1, { details = true })) do
    if mark[4].virt_text then
      return mark[2], mark[4]
    end
  end
  return nil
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
vim.fn.writefile({ "shared", "old" }, "a file")
jj("describe", "-m", "First change")
jj("new", "-m", "Second change")
vim.fn.writefile({ "shared", "new" }, "a file")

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

local workspace = vim.fn.fnamemodify(jj("workspace", "root"), ":~")
vim.fn.mkdir("nested")
vim.fn.chdir("nested")
local log = open()
assert(vim.bo[log].buflisted and api.nvim_buf_get_name(log) == "majjit://" .. workspace)
vim.fn.chdir(repo)
assert(#api.nvim_list_wins() == 1 and not vim.bo.modifiable)
assert(not vim.wo.number and not vim.wo.relativenumber)
local function header()
  return vim.fn.getline(1)
end
local prefix = "  repository: " .. workspace .. "  revset: "
assert(vim.startswith(header(), prefix .. "present(@)"), header())
assert(vim.fn.getline(2) == "" and vim.fn.line(".") == 3)
key("I")
assert(vim.endswith(header(), "  --ignore-immutable"))
key("I")
assert(not header():find("--ignore-immutable", 1, true))
key("La")
wait(function()
  return header() == prefix .. "all()"
end)
key("<Esc>99k")
assert(vim.fn.line(".") == 3 and api.nvim_get_current_line():find("@"))
for row = 1, 2 do
  api.nvim_win_set_cursor(0, { row, 0 })
  api.nvim_exec_autocmds("CursorMoved", { buffer = log })
  assert(vim.fn.line(".") == 3)
end
local function check_highlight(first, last)
  local ns = api.nvim_get_namespaces()["majjit-cursor"]
  local marks = api.nvim_buf_get_extmarks(log, ns, 0, -1, { details = true })
  assert(#marks == 1)
  local mark = marks[1]
  assert(mark[2] == first - 1 and mark[4].end_row == last and mark[4].hl_eol)
  assert(api.nvim_get_hl(0, { name = "MajjitSelected" }).bold)
end
check_highlight(3, 5)
local group = api.nvim_buf_get_extmarks(log, api.nvim_get_namespaces().majjit, 0, -1, { details = true })[1][4].hl_group
vim.cmd.colorscheme("default")
assert(next(api.nvim_get_hl(0, { name = group })))
key("j")
assert(api.nvim_get_current_line():find("modified a file"))
api.nvim_exec_autocmds("CursorMoved", { buffer = log })
check_highlight(6, 6)
key("<Up>")
assert(vim.fn.line(".") == 3)
api.nvim_win_set_cursor(0, { 4, 0 })
api.nvim_exec_autocmds("CursorMoved", { buffer = log })
check_highlight(3, 5)
key("<Down>")
assert(api.nvim_get_current_line():find("modified a file"))
key("k")
assert(vim.fn.line(".") == 3)
key("2j")
assert(vim.fn.getline(vim.fn.line(".") + 1):find("First change"))
key("99k")
assert(vim.fn.line(".") == 3)
api.nvim_win_set_cursor(0, { 4, 0 })
key("<Tab>")
assert(not contents():find("modified a file"))
check_highlight(3, 4)
local log_win = api.nvim_get_current_win()
majjit.open()
assert(api.nvim_get_current_buf() == log)
vim.cmd.vnew()
local split = api.nvim_get_current_win()
majjit.open()
assert(api.nvim_get_current_win() == split and api.nvim_get_current_buf() == log)
assert(api.nvim_win_get_buf(log_win) == log and not vim.wo.number and not vim.wo.relativenumber)
assert(not contents():find("modified a file"))
api.nvim_win_close(split, true)

vim.cmd.tabnew()
local second = open()
assert(second ~= log and contents():find("modified a file"))
majjit.open()
assert(api.nvim_get_current_buf() == second)
vim.cmd.enew()
vim.cmd.tabclose()
wait(function()
  return not api.nvim_buf_is_valid(second)
end)
assert(api.nvim_get_current_buf() == log and not contents():find("modified a file"))
key("j")
assert(vim.fn.getline(vim.fn.line(".") + 1):find("First change"))
key("k")
vim.o.columns = 120
key("?")
local wide = panel()
local help = vim.split(wide, "\n", { plain = true })
assert(help[1]:find("Commands") == 2)
assert(help[1]:find("General") == 39)
assert(select(2, wide:gsub("View diff", "")) == 1)
assert(help[2]:sub(18, 18):match("%S"))
assert(help[2]:find("Tab       Toggle folding", 1, true) == 39)
assert(help[3]:find("Enter     View diff", 1, true) == 39)
assert(help[10]:find("Bksp      Refresh log tree", 1, true) == 39)
assert(help[#help] == "" and help[#help - 1]:find("%S"))
vim.o.columns = 45
api.nvim_exec_autocmds("VimResized", {})
assert_menu_layout()
assert(panel():find(" General\n Tab       Toggle folding", 1, true))
vim.o.columns = 120
api.nvim_exec_autocmds("WinResized", {})
assert_menu_layout()
assert(panel() == wide)
key("j")
local selected = vim.fn.line(".")
assert(selected > 3)
vim.cmd.enew()
local return_to = api.nvim_get_current_buf()
assert(panel() == "" and api.nvim_buf_is_loaded(log))
majjit.open()
assert(api.nvim_get_current_buf() == log and vim.fn.line(".") == selected and panel() == "")
assert(not contents():find("modified a file") and header() == prefix .. "all()")
key("gp")
assert(panel():find("Git push") and panel():sub(-1) == "\n")
assert_menu_layout()
api.nvim_set_current_buf(return_to)
majjit.open()
assert(panel() == "")
key("t")
wait(function()
  return panel():find("Working copy changes") and not panel_spinner()
end)
assert(api.nvim_win_get_width(select(2, panel())) == api.nvim_win_get_width(0))
api.nvim_set_current_buf(return_to)
majjit.open()
assert(panel() == "")
key("q")
assert(panel() == "" and api.nvim_get_current_buf() == return_to and not api.nvim_buf_is_valid(log))
assert(vim.wo.number and vim.wo.relativenumber)

log = open()
assert(contents():find("modified a file"))
local origin = api.nvim_get_current_win()
vim.cmd.split()
local other = api.nvim_get_current_win()
api.nvim_set_current_win(origin)
key("l<Tab>")
wait(function()
  return contents():find(": shared")
end)
assert(api.nvim_get_current_line():find("modified a file"))
key("ll<Tab>")
assert(api.nvim_get_current_line():find("@@") and not contents():find(": shared"))
key("h")
assert(api.nvim_get_current_line():find("modified a file") and not contents():find("@@"))
key("ll")
assert(api.nvim_get_current_line():find(": shared"))
key("jo")
wait(function()
  return api.nvim_win_get_buf(origin) ~= log
end)
assert(api.nvim_win_get_buf(other) == log)
api.nvim_win_close(other, true)
assert(api.nvim_get_current_line() == "new" and vim.bo.modifiable and vim.fn.expand("%:t") == "a file")
assert(open() == log and api.nvim_get_current_line():find(": old"))
vim.fn.search("First change")
key("<Tab>")
wait(function()
  return contents():find("new file a file")
end)
key("ll")
wait(function()
  return api.nvim_get_current_line():find("@@")
end)
key("ljo")
wait(function()
  return api.nvim_get_current_buf() ~= log
end)
local revision = api.nvim_get_current_buf()
local commit = jj("log", "-r", "@-", "--no-graph", "-T", "commit_id.short(8)")
assert(api.nvim_buf_get_name(revision) == ("majjit://%s/a file"):format(commit))
assert(vim.bo.buflisted and vim.bo.bufhidden == "")
assert(api.nvim_get_current_line() == "old" and vim.bo.readonly and not vim.bo.modifiable)
assert(open() == log and api.nvim_get_current_line():find(": old"))
assert(api.nvim_buf_is_loaded(revision) and panel() == "")
key("ko")
wait(function()
  return api.nvim_get_current_buf() ~= log
end)
assert(api.nvim_get_current_buf() == revision and api.nvim_get_current_line() == "shared")
vim.cmd.bdelete()
assert(open() == log)
key("jo")
wait(function()
  return api.nvim_get_current_buf() ~= log
end)
assert(api.nvim_get_current_line() == "old" and vim.bo.readonly and not vim.bo.modifiable)
assert(open() == log)
key("q")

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
  return panel():find("Working copy changes") and not panel_spinner()
end)
local function has_terminal()
  for _, b in ipairs(api.nvim_list_bufs()) do
    if api.nvim_buf_is_valid(b) and vim.bo[b].buftype == "terminal" then
      return true
    end
  end
  return false
end

-- JJ_EDITOR in the environment is overridden by the native Neovim ui.editor
vim.env.JJ_EDITOR = "false"
key("dD")
wait(function()
  return api.nvim_buf_get_name(0):match("%.jjdescription$") ~= nil
end)
assert(vim.bo.buftype == "")
assert(not has_terminal())
vim.cmd.quit()
wait(function()
  return panel():find("Cancelled")
end)
assert(vim.bo.filetype == "majjit")
assert(not contents():find("Native description"))

key("dD")
wait(function()
  return api.nvim_buf_get_name(0):match("%.jjdescription$") ~= nil
end)
assert(vim.bo.buftype == "")
assert(not has_terminal())
api.nvim_buf_set_lines(0, 0, 1, false, { "Native description" })
vim.cmd("wq")
wait(function()
  return contents():find("Native description")
end)
assert(vim.bo.filetype == "majjit")
assert(not has_terminal())
assert(jj("log", "-r", "@", "--no-graph", "-T", "description"):find("Native description"))

-- Closing commit editor without saving cancels instead of creating an empty commit
key("cc")
wait(function()
  return api.nvim_buf_get_name(0):match("%.jjdescription$") ~= nil
end)
assert(not has_terminal())
vim.cmd.quit()
wait(function()
  return panel():find("Cancelled")
end)
assert(vim.bo.filetype == "majjit")
assert(jj("log", "-r", "@", "--no-graph", "-T", "description"):find("Native description"))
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

-- Inline diffs keep raw source text with per-hunk number columns and source byte offsets
local fixture = {
  "local M = {}",
  "local unused = true",
  "",
  "function M.greet(name)",
  '\treturn "héllo " .. name .. "?"',
  "end",
  "",
  "function M.one() return 1 end",
  "function M.two() return 2 end",
  "function M.three() return 3 end",
  "function M.four() return 4 end",
  "function M.five() return 5 end",
  "",
  "return M",
}
local removed = fixture[5]
jj("new", "-m", "Fixture base")
vim.fn.writefile(fixture, "fixture.lua")
jj("new", "-m", "Fixture change")
table.remove(fixture, 2)
fixture[4] = '\treturn "héllo " .. name .. "!"'
table.insert(fixture, 12, "function M.six() return 6 end")
vim.fn.writefile(fixture, "fixture.lua")
local added, context = fixture[4], fixture[9]

-- Returns the buffer row and the byte column where its source text starts
local function diff_row(columns, text)
  for row, line in ipairs(api.nvim_buf_get_lines(0, 0, -1, false)) do
    if vim.endswith(line, columns .. ": " .. text) then
      return row, #line - #text
    end
  end
end

local function highlight(row, group)
  for _, mark in ipairs(api.nvim_buf_get_extmarks(0, -1, { row - 1, 0 }, { row - 1, -1 }, { details = true })) do
    local details = mark[4]
    if details.hl_group == group then
      return vim.fn.getline(row):sub(mark[3] + 1, details.end_col)
    end
  end
end

local function open_fixture()
  open()
  vim.fn.search("modified fixture.lua")
  key("<Tab>")
  wait(function()
    return diff_row("10  9", context)
  end)
end

-- Opening a folded file starts at its first change without unfolding it
open()
vim.fn.search("modified fixture.lua")
key("o")
wait(function()
  return vim.fn.expand("%:t") == "fixture.lua"
end)
assert(vim.fn.line(".") == 2 and api.nvim_get_current_line() == "")
open()
assert(api.nvim_get_current_line():find("modified fixture.lua") and not contents():find("@@"))
-- A file loaded for open still unfolds cleanly in the same session
key("<Tab>")
assert(diff_row("10  9", context))
key("q")

open_fixture()
local deleted, base = diff_row("5  ", removed)
local inserted, inserted_base = diff_row("  4", added)
assert(deleted and inserted == deleted + 1 and inserted_base == base, contents())
assert(select(2, diff_row("1 1", "local M = {}")) == base)
assert(select(2, diff_row("2  ", "local unused = true")) == base)
assert(select(2, diff_row("8 7", "function M.one() return 1 end")) == base)
local unchanged, wide = diff_row("10  9", context)
assert(wide == base + 2 and select(2, diff_row("   12", fixture[12])) == wide)
assert(vim.fn.getline(unchanged - 1):find("@@ -10,5 +9,6 @@", 1, true))
assert(contents():find("@@ -1,8 +1,7 @@", 1, true))
assert(highlight(deleted, "DifftRemovedLine") and highlight(inserted, "DifftAddedLine"))
assert(not highlight(unchanged, "DifftRemovedLine") and not highlight(unchanged, "DifftAddedLine"))
assert(highlight(deleted, "DifftRemoved") == '"?"')
assert(highlight(inserted, "DifftAdded") == '"!"')
for _, row in ipairs({ deleted, inserted }) do
  assert(highlight(row, "@keyword.return.lua") == "return")
  assert(highlight(row, "@variable.lua") == "name")
end
assert(highlight(unchanged, "@number.lua") == "3")

-- An unfolded file reloads its hunks when the log refreshes
fixture[12] = "function M.seven() return 7 end"
vim.fn.writefile(fixture, "fixture.lua")
jj("status")
wait(function()
  return diff_row("   12", fixture[12])
end)
assert(not contents():find("M.six", 1, true))
assert(vim.fn.search("@@ -10,5 +9,6 @@", "cw") > 0)
key("<Tab>")
assert(not contents():find(context, 1, true) and diff_row("1 1", "local M = {}"))
key("<Tab>")
wait(function()
  return diff_row("   12", fixture[12])
end)

-- Opening a hunk header starts at the first change in that hunk
assert(vim.fn.search("@@ -10,5 +9,6 @@", "cw") > 0)
key("o")
wait(function()
  return vim.fn.expand("%:t") == "fixture.lua"
end)
assert(vim.fn.line(".") == 12 and api.nvim_get_current_line() == fixture[12])
open()

-- A deleted row opens at its old line and other rows at their new line
api.nvim_win_set_cursor(0, { diff_row("5  ", removed), 0 })
key("o")
wait(function()
  return vim.fn.expand("%:t") == "fixture.lua"
end)
assert(vim.fn.line(".") == 5 and api.nvim_get_current_line() == "end")
open()
assert(vim.fn.line(".") == deleted and diff_row("10  9", context))
api.nvim_win_set_cursor(0, { diff_row("10  9", context), 0 })
key("o")
wait(function()
  return vim.fn.expand("%:t") == "fixture.lua"
end)
assert(api.nvim_get_current_line() == context)
open()

local difft = require("majjit.difftastic")
local orig_open, opened = difft.open, nil
difft.open = function(target, opts)
  opened = { target = target, opts = opts }
end
local change = jj("log", "-r", "@", "--no-graph", "-T", "change_id.short(8)")
local base_change = jj("log", "-r", "@-", "--no-graph", "-T", "change_id.short(8)")
local branch = { from = ("fork_point(trunk()|%s)"):format(change), to = change }
key("v")
local view_menu = panel()
assert(view_menu:find("v Selection", 1, true))
assert(view_menu:find("f From selection to @", 1, true))
assert(view_menu:find("m Selection from trunk fork point", 1, true))
assert(view_menu:find("t From @ to selection", 1, true))
assert(view_menu:find("V From selection to destination", 1, true))
key("m")
assert(vim.deep_equal(opened.target, branch))
assert(vim.deep_equal(opened.opts, { file = "fixture.lua", line = 9, side = "new" }))
key("vf")
assert(vim.deep_equal(opened.target, { from = change, to = "@" }))
assert(vim.deep_equal(opened.opts, { file = "fixture.lua", line = 9, side = "old" }))
key("vt")
assert(vim.deep_equal(opened.target, { from = "@", to = change }))
assert(vim.deep_equal(opened.opts, { file = "fixture.lua", line = 9, side = "new" }))
key("vV")
assert(panel():find("Select destination", 1, true))
assert(vim.fn.search("Fixture base", "cw") > 0)
key("<CR>")
assert(vim.deep_equal(opened.target, { from = change, to = base_change }))
assert(vim.deep_equal(opened.opts, { file = "fixture.lua" }))
api.nvim_win_set_cursor(0, { diff_row("5  ", removed), 0 })
key("vm")
assert(vim.deep_equal(opened.target, branch))
assert(vim.deep_equal(opened.opts, { file = "fixture.lua" }))
key("vv")
assert(opened.target == change and vim.deep_equal(opened.opts, { file = "fixture.lua", line = 5, side = "old" }))
key("@vm")
assert(vim.deep_equal(opened.target, branch) and vim.deep_equal(opened.opts, {}))
difft.open = orig_open

key("q")

-- Opening a folded historical revision or a file with an EOF deletion lands on the first change
jj("new", "-m", "EOF deletion")
table.remove(fixture, #fixture)
table.remove(fixture, #fixture)
vim.fn.writefile(fixture, "fixture.lua")
open()
vim.fn.search("modified fixture.lua")
key("o")
wait(function()
  return vim.fn.expand("%:t") == "fixture.lua"
end)
assert(vim.fn.line(".") == #fixture and api.nvim_get_current_line() == fixture[#fixture])
open()
vim.fn.search("Fixture change")
key("<Tab>")
wait(function()
  return contents():find("Fixture change.-\n.-modified fixture.lua")
end)
assert(vim.fn.search("Fixture change", "cw") > 0)
key("j")
assert(api.nvim_get_current_line():find("modified fixture.lua"))
key("o")
wait(function()
  return api.nvim_buf_get_name(0):find("/fixture.lua", 1, true)
end)
assert(vim.fn.line(".") == 2 and vim.bo.readonly and not vim.bo.modifiable)
open()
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

-- :bdelete leaves an unloaded buffer holding the name; reopening reclaims it
log = open()
vim.cmd.bdelete()
local reopened = open()
assert(reopened ~= log and api.nvim_buf_get_name(reopened) == "majjit://" .. workspace)

-- Closing the originating tab keeps a majjit buffer that is visible in another tab
local origin_tab = api.nvim_get_current_tabpage()
vim.cmd.tabnew()
api.nvim_set_current_buf(reopened)
api.nvim_set_current_tabpage(origin_tab)
vim.cmd.tabclose()
vim.wait(50, function()
  return false
end)
assert(api.nvim_buf_is_valid(reopened) and api.nvim_get_current_buf() == reopened)
key("q")
