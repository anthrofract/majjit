local api = vim.api
local ns = api.nvim_create_namespace("majjit")
local views = {}

local function draw(buf, text)
  vim.bo[buf].modifiable = true
  api.nvim_buf_set_lines(buf, 0, -1, false, text.lines)
  vim.bo[buf].modifiable = false
  api.nvim_buf_clear_namespace(buf, ns, 0, -1)
  for _, mark in ipairs(text.marks) do
    api.nvim_buf_set_extmark(buf, ns, mark[1], mark[2], { end_col = mark[3], hl_group = mark[4] })
  end
end

local function wake()
  for _, poll in pairs(views) do
    poll()
  end
end

local function open(view, panel_factory)
  local previous = api.nvim_get_current_buf()
  local buf = api.nvim_create_buf(false, true)
  local panel, scroll = panel_factory(draw, buf)
  local opts = { buffer = buf, nowait = true }
  local mapped = {}
  local apply
  local function map(key)
    vim.keymap.set("n", key, function()
      apply(view:key(vim.fn.line("."), key))
    end, opts)
  end

  local function bindings()
    local active = {}
    for _, key in ipairs(view:bindings()) do
      active[key] = true
      if not mapped[key] then
        map(key)
      end
    end
    for key in pairs(mapped) do
      if not active[key] then
        vim.keymap.del("n", key, { buffer = buf })
      end
    end
    mapped = active
  end

  apply = function(update)
    if not update then
      return
    end
    if update.log then
      draw(buf, update.log)
    end
    local win = vim.fn.bufwinid(buf)
    if update.cursor and win ~= -1 then
      api.nvim_win_set_cursor(win, { update.cursor, 0 })
    end
    if update.ignore_immutable ~= nil then
      local warning = api.nvim_create_namespace("majjit-warning")
      api.nvim_buf_clear_namespace(buf, warning, 0, -1)
      if update.ignore_immutable then
        api.nvim_buf_set_extmark(buf, warning, 0, 0, {
          virt_text = { { "--ignore-immutable", "WarningMsg" } },
          virt_text_pos = "right_align",
        })
      end
    end
    bindings()
    panel(update.panel)
    local prompt = update.prompt
    if prompt then
      local function answer(value, index)
        if views[buf] then
          view:answer(value, index)
        end
      end
      if prompt.items then
        vim.ui.select(prompt.items, { prompt = prompt.title }, function(_, index)
          answer(nil, index)
        end)
      else
        vim.ui.input({ prompt = prompt.title .. ": ", default = prompt.initial }, function(value)
          answer(value)
        end)
      end
    end
  end

  views[buf] = function()
    local ok, update = pcall(view.poll, view)
    if not ok then
      api.nvim_buf_delete(buf, { force = true })
      vim.notify(tostring(update), vim.log.levels.ERROR)
    else
      apply(update)
    end
  end
  api.nvim_create_autocmd("BufWipeout", {
    buffer = buf,
    once = true,
    callback = function()
      views[buf] = nil
      view:close()
      panel(nil)
    end,
  })
  vim.bo[buf].bufhidden = "wipe"
  vim.bo[buf].modifiable = false
  vim.bo[buf].filetype = "majjit"
  for _, key in ipairs({ "l", "h", "H", "<Right>", "<Left>", "<S-Left>", "<Tab>", "@", "?", "I", "<BS>", "<Esc>" }) do
    map(key)
  end
  bindings()
  for key, delta in pairs({ ["<C-f>"] = 1, ["<C-b>"] = -1 }) do
    vim.keymap.set("n", key, function()
      if not scroll(delta) then
        vim.cmd.normal({ vim.keycode(key), bang = true })
      end
    end, opts)
  end
  vim.keymap.set("n", "q", function()
    if api.nvim_buf_is_valid(previous) then
      api.nvim_set_current_buf(previous)
    else
      api.nvim_buf_delete(buf, { force = true })
    end
  end, opts)
  api.nvim_set_current_buf(buf)
end

local function init(start, panel_factory)
  return {
    open = function()
      open(start(vim.fn.getcwd()), panel_factory)
    end,
  }
end

return { init = init, wake = vim.schedule_wrap(wake) }
