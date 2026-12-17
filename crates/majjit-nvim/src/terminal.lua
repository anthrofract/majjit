local api = vim.api

-- Runs an interactive command in a temporary bottom terminal split. Calls
-- done(success, output) when it exits, or done(nil) if the terminal is closed
-- first. Returns a function that stops the command without calling done.
return function(cmd, done, origin)
  local buf = api.nvim_create_buf(false, true)
  local finished = false

  local function close()
    local focused = api.nvim_get_current_buf() == buf
    if focused then
      vim.cmd.stopinsert()
    end
    if api.nvim_buf_is_valid(buf) then
      api.nvim_buf_delete(buf, { force = true })
    end
    if focused and api.nvim_win_is_valid(origin) then
      api.nvim_set_current_win(origin)
    end
  end

  local focus = api.nvim_get_current_win() == origin
  local win = api.nvim_open_win(buf, focus, { split = "below", win = origin })
  local ok, job = pcall(api.nvim_win_call, win, function()
    return vim.fn.jobstart(cmd.argv, {
      term = true,
      cwd = cmd.cwd,
      env = cmd.env,
      on_exit = function(_, code)
        if finished then
          return
        end
        finished = true
        local lines = api.nvim_buf_get_lines(buf, 0, -1, false)
        while #lines > 0 and lines[#lines]:match("^%s*$") do
          lines[#lines] = nil
        end
        if code ~= 0 then
          lines[#lines + 1] = ("%s exited with code %d"):format(cmd.argv[1], code)
        end
        close()
        done(code == 0, table.concat(lines, "\n"))
      end,
    })
  end)
  local function cleanup()
    finished = true
    close()
  end

  if not ok or job <= 0 then
    close()
    local message = ok and ("failed to start %s"):format(cmd.argv[1]) or job
    vim.schedule(function()
      if not finished then
        finished = true
        done(false, message)
      end
    end)
    return cleanup
  end

  vim.bo[buf].bufhidden = "wipe"
  api.nvim_create_autocmd("BufWipeout", {
    buffer = buf,
    once = true,
    callback = function()
      if not finished then
        finished = true
        done(nil)
      end
    end,
  })
  if focus then
    vim.cmd.startinsert()
  end
  return cleanup
end
