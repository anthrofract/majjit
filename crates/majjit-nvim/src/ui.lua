local api = vim.api
local ns = api.nvim_create_namespace("majjit")
local cursor_ns = api.nvim_create_namespace("majjit-cursor")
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

local function open_file(win, file)
  if not file.contents then
    local buf = vim.fn.bufadd(file.path)
    vim.bo[buf].buflisted = true
    api.nvim_win_set_buf(win, buf)
    return
  end
  local buf = api.nvim_create_buf(false, true)
  vim.bo[buf].bufhidden = "wipe"
  api.nvim_buf_set_name(buf, ("majjit://%s/%d/%s"):format(file.commit, buf, file.path))
  local lines = vim.split(file.contents, "\n", { plain = true })
  if lines[#lines] == "" then
    table.remove(lines)
  end
  api.nvim_buf_set_lines(buf, 0, -1, false, lines)
  vim.bo[buf].modifiable = false
  vim.bo[buf].readonly = true
  vim.bo[buf].filetype = vim.filetype.match({ filename = file.path, buf = buf }) or ""
  api.nvim_win_set_buf(win, buf)
end

local function open_diff(diff)
  local ok, difft = pcall(require, "difftastic-nvim")
  if not ok then
    vim.notify("Majjit: vv requires difftastic.nvim", vim.log.levels.ERROR)
    return
  end

  difft.open(diff.change, { file = diff.path })
end

local function open(view, panel_factory, run)
  local previous = api.nvim_get_current_buf()
  local buf = api.nvim_create_buf(false, true)
  local win = api.nvim_get_current_win()
  local panel, scroll, resize = panel_factory(draw)
  local opts = { buffer = buf, nowait = true }
  local mapped = {}
  local cleanup
  local pending
  local apply

  local function highlight_node(target)
    local first, after = view:node_range(api.nvim_win_get_cursor(target)[1], 0)
    if not first then
      api.nvim_buf_clear_namespace(buf, cursor_ns, 0, -1)
      return
    end
    api.nvim_buf_set_extmark(buf, cursor_ns, first - 1, 0, {
      id = 1,
      end_row = after and after - 1 or api.nvim_buf_line_count(buf),
      hl_group = "CursorLine",
      hl_eol = true,
      priority = 1,
    })
  end

  local function begin_command()
    win = api.nvim_get_current_win()
    -- A picker can hide without calling its completion callback
    if pending then
      pending = nil
      apply(view:cancel_prompt())
    end
  end

  local function map(key)
    vim.keymap.set("n", key, function()
      begin_command()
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
    if update.cursor then
      api.nvim_win_set_cursor(win, { update.cursor, 0 })
    end
    if update.log or update.cursor then
      highlight_node(win)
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
    panel(update.panel, win)
    if update.diff then
      open_diff(update.diff)
    elseif update.file then
      local ok, err = pcall(open_file, win, update.file)
      if views[buf] then
        update.reply(ok, err)
      end
    elseif update.command then
      local cmd = update.command
      local function done(success, output)
        cleanup = nil
        if views[buf] then
          update.reply(success, output)
        end
      end
      if cmd.interactive then
        cleanup = run(cmd, done, win)
      else
        local ok, job = pcall(
          vim.system,
          cmd.argv,
          { cwd = cmd.cwd, env = cmd.env, text = true },
          vim.schedule_wrap(function(result)
            done(result.code == 0, result.stdout .. result.stderr)
          end)
        )
        if ok then
          cleanup = function()
            job:kill(15)
          end
        else
          done(false, tostring(job))
        end
      end
    end
    local prompt = update.prompt
    if prompt then
      pending = prompt
      local function answer(value, index)
        if views[buf] and pending == prompt then
          pending = nil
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
    local ok, err = pcall(function()
      if not api.nvim_win_is_valid(win) or api.nvim_win_get_buf(win) ~= buf then
        win = vim.fn.win_findbuf(buf)[1]
      end
      apply(view:poll())
      if views[buf] then
        view:refresh(api.nvim_win_get_cursor(win)[1])
      end
    end)
    if not ok then
      if views[buf] then
        api.nvim_buf_delete(buf, { force = true })
      end
      vim.notify(tostring(err), vim.log.levels.ERROR)
    end
  end
  api.nvim_create_autocmd({ "CursorMoved", "WinEnter" }, {
    buffer = buf,
    callback = function()
      highlight_node(0)
    end,
  })
  local resize_id = api.nvim_create_autocmd({ "VimResized", "WinResized" }, { callback = resize })
  local colors = api.nvim_create_autocmd("ColorScheme", {
    callback = function()
      view:recolor()
    end,
  })
  api.nvim_create_autocmd("BufWipeout", {
    buffer = buf,
    once = true,
    callback = function()
      views[buf] = nil
      api.nvim_del_autocmd(colors)
      api.nvim_del_autocmd(resize_id)
      view:close()
      panel(nil)
      if cleanup then
        cleanup()
      end
    end,
  })
  vim.bo[buf].bufhidden = "wipe"
  vim.bo[buf].modifiable = false
  vim.bo[buf].filetype = "majjit"
  for _, key in ipairs({ "l", "h", "H", "<Right>", "<Left>", "<S-Left>", "<Tab>", "@", "?", "I", "<BS>", "<Esc>" }) do
    map(key)
  end
  bindings()
  for _, key in ipairs({ "<RightMouse>", "<2-RightMouse>", "<3-RightMouse>", "<4-RightMouse>" }) do
    vim.keymap.set("n", key, function()
      local mouse = vim.fn.getmousepos()
      if mouse.line == 0 or api.nvim_win_get_buf(mouse.winid) ~= buf then
        return key
      end
      return "<LeftMouse><Tab>"
    end, { buffer = buf, expr = true, remap = true })
  end
  -- The first click already positioned the cursor and may have scrolled the log
  vim.keymap.set("n", "<2-LeftMouse>", "<Tab>", { buffer = buf, remap = true })
  for key, delta in pairs({ j = 1, k = -1, ["<Down>"] = 1, ["<Up>"] = -1 }) do
    vim.keymap.set("n", key, function()
      begin_command()
      local row = view:node_range(vim.fn.line("."), delta * vim.v.count1)
      if row then
        api.nvim_win_set_cursor(win, { row, 0 })
      end
    end, opts)
  end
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
  local ok, err = pcall(api.nvim_set_current_buf, buf)
  if not ok then
    api.nvim_buf_delete(buf, { force = true })
    error(err)
  end
  vim.wo[win][0].number = false
  vim.wo[win][0].relativenumber = false
  vim.wo[win][0].cursorline = false
end

local function init(start, panel_factory, run)
  return {
    open = function()
      open(start(vim.fn.getcwd()), panel_factory, run)
    end,
  }
end

return { init = init, wake = vim.schedule_wrap(wake) }
