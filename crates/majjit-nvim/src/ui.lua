local api = vim.api
local ns = api.nvim_create_namespace("majjit")
local cursor_ns = api.nvim_create_namespace("majjit-cursor")
local first_node = 3
local views = {}

local function draw(buf, text, start, stop)
  start, stop = start or 0, stop or -1
  api.nvim_buf_clear_namespace(buf, ns, start, stop)
  vim.bo[buf].modifiable = true
  api.nvim_buf_set_lines(buf, start, stop, false, text.lines)
  vim.bo[buf].modifiable = false
  local opts = {}
  for _, mark in ipairs(text.marks) do
    local line = start + mark[1]
    opts.hl_group, opts.priority = mark[4], mark[5]
    opts.end_col = mark[3] or 0
    opts.end_row = not mark[3] and line + 1 or nil
    opts.hl_eol = not mark[3]
    api.nvim_buf_set_extmark(buf, ns, line, mark[2], opts)
  end
end

local function draw_log(buf, log)
  local marks = log.marks
  for first, hunk in pairs(log.hunks) do
    for i, row in ipairs(hunk) do
      local index = first + i - 1
      local prefix = log.lines[index]
      log.lines[index] = prefix .. row.text
      if row.line_hl then
        marks[#marks + 1] = { index - 1, #prefix, nil, row.line_hl, 150 }
      end
      for _, span in ipairs(row.highlights) do
        marks[#marks + 1] =
          { index - 1, #prefix + span.start_col, #prefix + span.end_col, span.hl_group, span.priority }
      end
    end
  end
  draw(buf, log, first_node - 1)
end

local function wake()
  for _, poll in pairs(views) do
    poll()
  end
end

local function open_file(win, file)
  local buf
  if file.contents then
    local name = ("majjit://%s/%s"):format(file.commit:sub(1, 8), file.path)
    for _, existing in ipairs(api.nvim_list_bufs()) do
      if api.nvim_buf_get_name(existing) == name then
        if api.nvim_buf_is_loaded(existing) then
          buf = existing
          vim.bo[buf].buflisted = true
        else
          vim.cmd.bwipeout({ count = existing, bang = true })
        end
        break
      end
    end
    if not buf then
      buf = api.nvim_create_buf(true, true)
      vim.bo[buf].bufhidden = ""
      api.nvim_buf_set_name(buf, name)
      local lines = vim.split(file.contents, "\n", { plain = true })
      if lines[#lines] == "" then
        table.remove(lines)
      end
      api.nvim_buf_set_lines(buf, 0, -1, false, lines)
      vim.bo[buf].modifiable = false
      vim.bo[buf].readonly = true
      vim.bo[buf].filetype = vim.filetype.match({ filename = file.path, buf = buf }) or ""
    end
  else
    buf = vim.fn.bufadd(file.path)
    vim.bo[buf].buflisted = true
  end
  api.nvim_win_set_buf(win, buf)
  if file.line then
    api.nvim_win_set_cursor(win, { math.min(file.line, api.nvim_buf_line_count(buf)), 0 })
  end
end

local function open_diff(diff)
  local ok, difft = pcall(require, "difftastic-nvim")
  if not ok then
    vim.notify("Majjit: viewing diffs requires difftastic.nvim", vim.log.levels.ERROR)
    return
  end

  difft.open(diff.revset, { file = diff.path, line = diff.line, side = diff.side })
end

local function draw_header(buf, repository, revset, ignore_immutable)
  local line, marks = "", {}
  local function append(text, group)
    marks[#marks + 1] = { 0, #line, #line + #text, group }
    line = line .. text
  end
  append("repository: ", "MajjitLabel")
  append(repository, "MajjitValue")
  append("  revset: ", "MajjitLabel")
  append(revset, "MajjitValue")
  if ignore_immutable then
    append("  --ignore-immutable", "MajjitWarning")
  end
  draw(buf, { lines = { line, "" }, marks = marks }, 0, first_node - 1)
end

local function open(start, panel_factory, run, diff_factory)
  if views[api.nvim_get_current_buf()] then
    return
  end
  local existing = vim.t.majjit_buf
  if views[existing] then
    api.nvim_set_current_buf(existing)
    return
  end

  local cwd = vim.fn.getcwd()
  local root = vim.fs.root(cwd, ".jj")
  if not root then
    vim.notify("Not in a jj workspace", vim.log.levels.ERROR)
    return
  end
  local view = start(root, cwd)
  local buf = api.nvim_create_buf(true, true)
  local win = api.nvim_get_current_win()
  local panel, scroll, resize = panel_factory(draw, ns)
  local preload, load_diff = diff_factory(root)
  local opts = { buffer = buf, nowait = true }
  local mapped = {}
  local cleanup
  local pending
  local repository, revset, ignore_immutable
  local apply

  local function cursor_row(target)
    local row = api.nvim_win_get_cursor(target)[1]
    if row < first_node and api.nvim_buf_line_count(buf) >= first_node then
      api.nvim_win_set_cursor(target, { first_node, 0 })
      return first_node
    end
    return row
  end

  local function highlight_node(target)
    local first, after = view:node_range(cursor_row(target), 0)
    if not first then
      api.nvim_buf_clear_namespace(buf, cursor_ns, 0, -1)
      return
    end
    api.nvim_buf_set_extmark(buf, cursor_ns, first - 1, 0, {
      id = 1,
      end_row = after and after - 1 or api.nvim_buf_line_count(buf),
      hl_group = { "CursorLine", "MajjitSelected" },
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
      apply(view:key(cursor_row(win), key))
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
    if update.repository and not repository then
      local path = vim.fn.fnamemodify(update.repository, ":~")
      local name = "majjit://" .. path
      local taken = false
      for _, other in ipairs(api.nvim_list_bufs()) do
        if api.nvim_buf_get_name(other) == name then
          if views[other] or api.nvim_buf_is_loaded(other) then
            taken = true
          else
            vim.cmd.bwipeout({ count = other, bang = true })
          end
          break
        end
      end
      if not taken then
        api.nvim_buf_set_name(buf, name)
      end
      repository = vim.fn.strtrans(path)
    end
    if update.revset then
      revset = vim.fn.strtrans(update.revset)
    end
    if update.ignore_immutable ~= nil and (update.log or ignore_immutable ~= update.ignore_immutable) then
      ignore_immutable = update.ignore_immutable
      draw_header(buf, repository, revset, ignore_immutable)
    end
    if update.log then
      draw_log(buf, update.log)
      preload(update.log.files)
    end
    if update.cursor then
      api.nvim_win_set_cursor(win, { update.cursor, 0 })
    end
    if update.log or update.cursor then
      highlight_node(win)
    end
    bindings()
    -- A noninteractive command can arrive after its progress panel is already visible
    if update.panel or not update.command or update.command.interactive then
      panel(update.panel, win)
    end
    if update.inline then
      load_diff(update.inline, update.reply)
    elseif update.diff then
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
      local title = prompt.title .. ": "
      if prompt.items then
        vim.ui.select(prompt.items, { prompt = title }, function(_, index)
          answer(nil, index)
        end)
      else
        vim.ui.input({ prompt = title, default = prompt.initial }, function(value)
          answer(value)
        end)
      end
    end
  end

  local function poll(clear)
    if not win then
      return
    end
    local ok, err = pcall(function()
      if not api.nvim_win_is_valid(win) or api.nvim_win_get_buf(win) ~= buf then
        win = vim.fn.win_findbuf(buf)[1]
      end
      apply(view:poll(clear))
      if win and views[buf] and api.nvim_win_get_buf(win) == buf then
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
  vim.t.majjit_buf = buf
  views[buf] = poll
  api.nvim_create_autocmd("BufWinEnter", {
    buffer = buf,
    callback = function()
      win = api.nvim_get_current_win()
      vim.wo[win][0].number = false
      vim.wo[win][0].relativenumber = false
      vim.wo[win][0].cursorline = false
      local last = api.nvim_buf_get_mark(buf, '"')
      if last[1] >= first_node and api.nvim_win_get_cursor(win)[1] < first_node then
        api.nvim_win_set_cursor(win, last)
      end
      highlight_node(win)
      poll(true)
    end,
  })
  api.nvim_create_autocmd("BufHidden", {
    buffer = buf,
    callback = function()
      win, pending = nil, nil
      panel(nil)
    end,
  })
  api.nvim_create_autocmd({ "CursorMoved", "WinEnter" }, {
    buffer = buf,
    callback = function()
      highlight_node(0)
    end,
  })
  local resize_id = api.nvim_create_autocmd({ "VimResized", "WinResized" }, { callback = resize })
  view:recolor()
  local colors = api.nvim_create_autocmd("ColorScheme", {
    callback = function()
      view:recolor()
    end,
  })
  api.nvim_create_autocmd("BufUnload", {
    buffer = buf,
    once = true,
    callback = function()
      views[buf] = nil
      api.nvim_del_autocmd(colors)
      api.nvim_del_autocmd(resize_id)
      preload({})
      view:close()
      panel(nil)
      if cleanup then
        cleanup()
      end
    end,
  })
  vim.bo[buf].bufhidden = "hide"
  vim.bo[buf].modifiable = false
  vim.bo[buf].filetype = "majjit"
  for _, key in ipairs({ "l", "h", "H", "<Right>", "<Left>", "<S-Left>", "<Tab>", "@", "?", "I", "<BS>", "<Esc>" }) do
    map(key)
  end
  bindings()
  for _, key in ipairs({ "<RightMouse>", "<2-RightMouse>", "<3-RightMouse>", "<4-RightMouse>", "<2-LeftMouse>" }) do
    vim.keymap.set("n", key, function()
      local mouse = vim.fn.getmousepos()
      if mouse.line == 0 or api.nvim_win_get_buf(mouse.winid) ~= buf then
        return key
      end
      if mouse.line < first_node then
        return ""
      end
      -- The first left click already positioned the cursor and may have scrolled the log
      return key == "<2-LeftMouse>" and "<Tab>" or "<LeftMouse><Tab>"
    end, { buffer = buf, expr = true, remap = true })
  end
  local dragging_chrome = false
  api.nvim_create_autocmd("BufLeave", {
    buffer = buf,
    callback = function()
      dragging_chrome = false
    end,
  })
  vim.keymap.set("n", "<LeftMouse>", function()
    dragging_chrome = vim.fn.getmousepos().line == 0
    return "<LeftMouse>"
  end, { buffer = buf, expr = true })
  vim.keymap.set("n", "<LeftDrag>", function()
    return dragging_chrome and "<LeftDrag>" or ""
  end, { buffer = buf, expr = true })
  vim.keymap.set("n", "<LeftRelease>", function()
    if dragging_chrome then
      dragging_chrome = false
      return "<LeftRelease>"
    end
    return "<Plug>(MajjitNodeStart)"
  end, { buffer = buf, expr = true })
  for _, mod in ipairs({ "", "S-", "A-" }) do
    for _, count in ipairs({ "", "2-", "3-", "4-" }) do
      for _, button in ipairs({ "Left", "Right" }) do
        if (button == "Left" and (mod ~= "" or (count ~= "" and count ~= "2-"))) or (button == "Right" and mod ~= "") then
          local key = ("<%s%s%sMouse>"):format(mod, count, button)
          vim.keymap.set("n", key, function()
            local mouse = vim.fn.getmousepos()
            if mouse.line == 0 or api.nvim_win_get_buf(mouse.winid) ~= buf then
              return key
            end
            return ""
          end, { buffer = buf, expr = true })
        end
        if mod ~= "" or count ~= "" or button ~= "Left" then
          vim.keymap.set("n", ("<%s%s%sDrag>"):format(mod, count, button), "<Nop>", opts)
          vim.keymap.set("n", ("<%s%s%sRelease>"):format(mod, count, button), "<Nop>", opts)
        end
      end
    end
  end
  for key, delta in pairs({ j = 1, k = -1, ["<Down>"] = 1, ["<Up>"] = -1, ["<Plug>(MajjitNodeStart)"] = 0 }) do
    vim.keymap.set("n", key, function()
      begin_command()
      local row = view:node_range(cursor_row(win), delta * vim.v.count1)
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
    local previous = vim.fn.bufnr("#")
    if previous ~= -1 then
      api.nvim_set_current_buf(previous)
    end
    api.nvim_buf_delete(buf, { force = true })
  end, opts)
  local ok, err = pcall(api.nvim_set_current_buf, buf)
  if not ok then
    api.nvim_buf_delete(buf, { force = true })
    error(err)
  end
end

local function init(start, panel_factory, run, diff_factory)
  api.nvim_create_autocmd("TabClosedPre", {
    callback = function()
      local buf = vim.t.majjit_buf
      vim.schedule(function()
        if views[buf] and #vim.fn.win_findbuf(buf) == 0 then
          api.nvim_buf_delete(buf, { force = true })
        end
      end)
    end,
  })
  return {
    open = function()
      open(start, panel_factory, run, diff_factory)
    end,
  }
end

return { init = init, wake = vim.schedule_wrap(wake) }
