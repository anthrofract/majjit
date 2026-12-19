local api = vim.api

local function toml_string(s)
  return '"'
    .. s:gsub('[\\"%c]', function(c)
      return (c == "\\" or c == '"') and ("\\" .. c) or ("\\u%04x"):format(c:byte())
    end)
    .. '"'
end

local function ui_editor_config(shim_path)
  local parts = { vim.v.progpath, "--clean", "--headless", "-l", shim_path }
  for i, part in ipairs(parts) do
    parts[i] = toml_string(part)
  end
  return "ui.editor=[" .. table.concat(parts, ",") .. "]"
end

-- Opens jj's temporary editor file in a native bottom split and replies with 0
-- when saved before closing, or 1 (cancelled) when closed without saving.
local function open_editor(path, reply, origin, term_win)
  local current = api.nvim_get_current_win()
  local focus = current == origin or current == term_win
  if focus and current == term_win then
    vim.cmd.stopinsert()
  end

  local target = api.nvim_win_is_valid(origin) and origin or current
  local buf = vim.fn.bufadd(path)
  vim.bo[buf].buflisted = false
  vim.bo[buf].bufhidden = "wipe"
  vim.bo[buf].swapfile = false
  local win = api.nvim_open_win(buf, focus, { split = "below", win = target })

  local saved, replied, closing = false, false, false
  local function send(code, cancelled)
    if not replied then
      replied = true
      reply(code, cancelled)
    end
  end

  api.nvim_create_autocmd("BufWritePost", {
    buffer = buf,
    callback = function()
      saved = true
    end,
  })
  api.nvim_create_autocmd("BufWipeout", {
    buffer = buf,
    once = true,
    callback = function()
      send(saved and 0 or 1, not saved)
      if not closing and term_win and api.nvim_win_is_valid(term_win) then
        api.nvim_set_current_win(term_win)
      end
    end,
  })

  return function()
    closing = true
    send(1, false)
    if api.nvim_buf_is_valid(buf) then
      api.nvim_buf_delete(buf, { force = true })
    elseif api.nvim_win_is_valid(win) then
      api.nvim_win_close(win, true)
    end
  end
end

local function start_editor_bridge(shim_path, origin, term_win)
  local sock = vim.fn.tempname()
  local server = assert(vim.uv.new_pipe(false))
  local ok, err = pcall(function()
    assert(server:bind(sock))
  end)
  if not ok then
    if not server:is_closing() then
      server:close()
    end
    error(err)
  end

  local closed, cancelled, active_close = false, false, nil

  assert(server:listen(4, function(lerr)
    if lerr then
      return
    end
    local client = assert(vim.uv.new_pipe(false))
    if not server:accept(client) then
      client:close()
      return
    end
    local data = ""
    client:read_start(function(rerr, chunk)
      if rerr or not chunk then
        if not client:is_closing() then
          client:close()
        end
        return
      end
      data = data .. chunk
      local path = data:match("^(.-)%z")
      if not path then
        return
      end
      client:read_stop()
      vim.schedule(function()
        local function reply(code, was_cancelled)
          if was_cancelled then
            cancelled = true
          end
          if not client:is_closing() then
            client:write(tostring(code), function()
              if not client:is_closing() then
                client:close()
              end
            end)
          end
        end

        if closed or path == "" then
          reply(1, false)
          return
        end
        if active_close then
          active_close()
          active_close = nil
        end
        local close_editor
        close_editor = open_editor(path, function(code, was_cancelled)
          if active_close == close_editor then
            active_close = nil
          end
          reply(code, was_cancelled)
        end, origin, term_win)
        active_close = close_editor
      end)
    end)
  end))

  return {
    sock = sock,
    config = ui_editor_config(shim_path),
    was_cancelled = function()
      return cancelled
    end,
    close = function()
      if closed then
        return
      end
      closed = true
      if active_close then
        active_close()
        active_close = nil
      end
      if not server:is_closing() then
        server:close()
      end
      vim.uv.fs_unlink(sock)
    end,
  }
end

local function with_editor_args(cmd, bridge)
  local argv = { cmd.argv[1], "--config", bridge.config }
  for i = 2, #cmd.argv do
    argv[#argv + 1] = cmd.argv[i]
  end
  local env = vim.tbl_extend("force", cmd.env or {}, { MAJJIT_EDITOR_SOCK = bridge.sock })
  return argv, env
end

-- Runs a jj command either headlessly (with native Neovim ui.editor support) or
-- in a temporary bottom terminal split. Calls done(success, output) on exit, or
-- done(nil) if cancelled. Returns a function that stops the command without
-- calling done.
return function(shim_source)
  local shim_path

  local function ensure_shim()
    if not shim_path then
      local path = vim.fn.tempname() .. ".lua"
      local fd = assert(vim.uv.fs_open(path, "w", tonumber("600", 8)))
      assert(vim.uv.fs_write(fd, shim_source))
      assert(vim.uv.fs_close(fd))
      shim_path = path
    end
    return shim_path
  end

  return function(cmd, done, origin)
    local finished = false
    local bridge, close_term, kill_proc

    local function cleanup()
      finished = true
      if bridge then
        bridge.close()
      end
      if close_term then
        close_term()
      end
      if kill_proc then
        kill_proc()
      end
    end

    local function finish(code, output)
      if finished then
        return
      end
      finished = true
      local cancelled = bridge and bridge.was_cancelled() or false
      if bridge then
        bridge.close()
      end
      if close_term then
        close_term()
      end
      if code == nil or (code ~= 0 and cancelled) then
        done(nil)
      else
        done(code == 0, output)
      end
    end

    local function fail(message)
      if bridge then
        bridge.close()
      end
      if close_term then
        close_term()
      end
      vim.schedule(function()
        if not finished then
          finished = true
          done(false, tostring(message))
        end
      end)
      return cleanup
    end

    local term_win, term_buf, focus
    if cmd.terminal then
      term_buf = api.nvim_create_buf(false, true)
      focus = api.nvim_get_current_win() == origin
      term_win = api.nvim_open_win(term_buf, focus, { split = "below", win = origin })
      close_term = function()
        local focused = api.nvim_get_current_buf() == term_buf
        if focused then
          vim.cmd.stopinsert()
        end
        if api.nvim_buf_is_valid(term_buf) then
          api.nvim_buf_delete(term_buf, { force = true })
        end
        if focused and api.nvim_win_is_valid(origin) then
          api.nvim_set_current_win(origin)
        end
      end
    end

    local ok, result = pcall(function()
      return start_editor_bridge(ensure_shim(), origin, term_win)
    end)
    if not ok then
      return fail(result)
    end
    bridge = result

    local argv, env = with_editor_args(cmd, bridge)
    if cmd.terminal then
      local started, job = pcall(api.nvim_win_call, term_win, function()
        return vim.fn.jobstart(argv, {
          term = true,
          cwd = cmd.cwd,
          env = env,
          on_exit = function(_, code)
            local lines = api.nvim_buf_get_lines(term_buf, 0, -1, false)
            while #lines > 0 and lines[#lines]:match("^%s*$") do
              lines[#lines] = nil
            end
            if code ~= 0 then
              lines[#lines + 1] = ("%s exited with code %d"):format(cmd.argv[1], code)
            end
            finish(code, table.concat(lines, "\n"))
          end,
        })
      end)
      if not started or job <= 0 then
        return fail(started and ("failed to start %s"):format(cmd.argv[1]) or job)
      end
      vim.bo[term_buf].bufhidden = "wipe"
      api.nvim_create_autocmd("BufWipeout", {
        buffer = term_buf,
        once = true,
        callback = function()
          finish(nil)
        end,
      })
      if focus then
        vim.cmd.startinsert()
      end
      return cleanup
    end

    local started, proc = pcall(vim.system, argv, {
      cwd = cmd.cwd,
      env = env,
      text = true,
    }, function(obj)
      vim.schedule(function()
        local output = obj.stderr or ""
        if obj.code ~= 0 and output == "" then
          output = (obj.stdout and obj.stdout ~= "") and obj.stdout
            or ("%s exited with code %d"):format(cmd.argv[1], obj.code)
        end
        finish(obj.code, output)
      end)
    end)
    if not started then
      return fail(proc)
    end
    kill_proc = function()
      pcall(proc.kill, proc, "sigterm")
    end
    return cleanup
  end
end
