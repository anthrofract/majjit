local api = vim.api
local gap = 2
local above = { "", "─", "", "", "", "", "", "" }
local below = { "", "", "", "", "", "─", "", "" }

-- Menu labels are ASCII, so display widths and byte offsets coincide
local function columns(text, width)
  local stride = 1
  for _, line in ipairs(text.lines) do
    stride = math.max(stride, #line + gap)
  end
  local count = math.max(1, math.floor((width + gap) / stride))
  local height = math.ceil(#text.lines / count)
  local rows = {}
  for i, line in ipairs(text.lines) do
    local row = (i - 1) % height + 1
    local prefix = rows[row] or ""
    local offset = math.floor((i - 1) / height) * stride
    rows[row] = prefix .. string.rep(" ", offset - #prefix) .. line
  end
  for _, mark in ipairs(text.marks) do
    local offset = math.floor(mark[1] / height) * stride
    mark[1], mark[2], mark[3] = mark[1] % height, mark[2] + offset, mark[3] + offset
  end
  text.lines = rows
end

return function(draw, buf)
  local win

  local function open()
    return win and api.nvim_win_is_valid(win)
  end

  local function top(line)
    api.nvim_win_call(win, function()
      vim.fn.winrestview({ topline = line, lnum = line, col = 0 })
    end)
  end

  local function panel(text)
    if not text then
      if open() then
        api.nvim_win_close(win, true)
      end
      win = nil
      return
    end
    local anchor = vim.fn.bufwinid(buf)
    if anchor == -1 then
      return
    end
    local width, room = api.nvim_win_get_width(anchor), api.nvim_win_get_height(anchor) - 1
    if text.menu then
      columns(text, width)
    end
    local height = math.max(1, math.min(#text.lines, room))
    local row, border = room - height, above
    local cursor = api.nvim_win_call(anchor, vim.fn.winline)
    if cursor > row and cursor > height + 1 then
      row, border = 0, below
    end
    local config = {
      relative = "win",
      win = anchor,
      row = row,
      col = 0,
      width = width,
      height = height,
      border = border,
      focusable = false,
    }
    if open() then
      api.nvim_win_set_config(win, config)
    else
      local buf = api.nvim_create_buf(false, true)
      vim.bo[buf].bufhidden = "wipe"
      config.style, config.noautocmd = "minimal", true
      win = api.nvim_open_win(buf, false, config)
      vim.wo[win][0].scrolloff = 0
      vim.wo[win][0].wrap = false
    end
    draw(api.nvim_win_get_buf(win), text)
    top(1)
  end

  -- Scrolls the panel by delta pages; false when no panel is shown.
  local function scroll(delta)
    if not open() then
      return false
    end
    local height = api.nvim_win_get_height(win)
    local last = math.max(1, api.nvim_buf_line_count(api.nvim_win_get_buf(win)) - height + 1)
    local first = api.nvim_win_call(win, function()
      return vim.fn.line("w0")
    end)
    top(math.min(math.max(first + delta * height, 1), last))
    return true
  end

  return panel, scroll
end
