local api = vim.api
local max_entries = 16
local frames = { "⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏" }
local border_sizes = { [""] = 0, none = 0, shadow = 1 }

local function columns(groups, width)
  local lines, marks = {}, {}
  local top, left, widest = 1, 1, 0
  for _, group in ipairs(groups) do
    local positions = {}
    for first = 1, #group.lines, max_entries do
      local last = math.min(first + max_entries - 1, #group.lines)
      local heading = first == 1 and group.heading or ""
      local size = vim.fn.strdisplaywidth(heading)
      for i = first, last do
        size = math.max(size, vim.fn.strdisplaywidth(group.lines[i]))
      end
      if left > 1 and left + size > width then
        top, left = #lines + 2, 1
        lines[#lines + 1] = ""
      end

      local function append(row, value)
        local prefix = lines[row] or ""
        local padding = left - vim.fn.strdisplaywidth(prefix)
        lines[row] = prefix .. string.rep(" ", padding) .. value
        return #prefix + padding
      end

      local offset = append(top, heading)
      if heading ~= "" then
        marks[#marks + 1] = { top - 1, offset, offset + #heading, "MajjitLabel" }
      end
      for i = first, last do
        local row = top + 1 + i - first
        positions[i] = { row - 1, append(row, group.lines[i]) }
      end
      widest = math.max(widest, left + size)
      local stride = 42
      if #group.lines > max_entries then
        stride = first == 1 and 16 or 21
      end
      left = left + math.max(stride, size + 1)
    end
    for _, mark in ipairs(group.marks) do
      local pos = positions[mark[1] + 1]
      marks[#marks + 1] = { pos[1], pos[2] + mark[2], pos[2] + mark[3], mark[4] }
    end
  end
  return { lines = lines, marks = marks }, math.min(width, widest + 1)
end

return function(draw, ns)
  local win, anchor, groups
  local width, room, panel_width
  local timer, spinner
  local frame = 1

  local function open()
    return win and api.nvim_win_is_valid(win)
  end

  local function stop_spinner()
    if timer then
      timer:close()
      timer = nil
    end
    spinner, frame = nil, 1
  end

  local function draw_spinner()
    if not spinner or not open() or not api.nvim_buf_is_valid(spinner.buf) then
      stop_spinner()
      return
    end
    spinner.mark = api.nvim_buf_set_extmark(spinner.buf, ns, spinner.row, 0, {
      id = spinner.mark,
      virt_text = { { frames[frame] } },
      virt_text_pos = "eol",
    })
  end

  local function spin(buf, row)
    spinner = { buf = buf, row = row }
    draw_spinner()
    if timer then
      return
    end
    local active = assert(vim.uv.new_timer())
    timer = active
    active:start(
      80,
      80,
      vim.schedule_wrap(function()
        if timer ~= active then
          return
        end
        frame = frame % #frames + 1
        draw_spinner()
      end)
    )
  end

  local function top(line)
    api.nvim_win_call(win, function()
      vim.fn.winrestview({ topline = line, lnum = line, col = 0 })
    end)
  end

  local function layout(text)
    local border = border_sizes[vim.o.winborder] or 2
    local w = math.max(1, api.nvim_win_get_width(anchor) - border)
    local h = math.max(1, api.nvim_win_get_height(anchor) - border)
    if not text and width == w and room == h then
      return
    end
    if not groups then
      panel_width = w
    elseif text or w ~= width then
      text, panel_width = columns(groups, w)
    end
    width, room = w, h
    if text then
      text.lines[#text.lines + 1] = ""
    end
    local count = text and #text.lines or api.nvim_buf_line_count(api.nvim_win_get_buf(win))
    local height = math.min(count, room)
    local row = room - height
    local cursor = api.nvim_win_call(anchor, vim.fn.winline)
    if cursor > row and cursor > height + border then
      row = 0
    end
    local config = {
      relative = "win",
      win = anchor,
      row = row,
      col = width - panel_width,
      width = panel_width,
      height = height,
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
    if text then
      local buf = api.nvim_win_get_buf(win)
      draw(buf, text)
      if text.running_row then
        spin(buf, text.running_row)
      end
    end
    if spinner then
      top(math.min(spinner.row + 1, count - height + 1))
    elseif text then
      top(1)
    end
  end

  local function panel(text, origin)
    if not text then
      stop_spinner()
      if open() then
        api.nvim_win_close(win, true)
      end
      win, anchor, groups = nil, nil, nil
      return
    end
    if not text.running_row then
      stop_spinner()
    end
    anchor, groups = origin, text.groups
    layout(text)
  end

  local function resize()
    if open() and api.nvim_win_is_valid(anchor) then
      layout()
    end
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

  return panel, scroll, resize
end
