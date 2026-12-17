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

local function apply(buf, update)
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
end

local function wake()
  for buf, view in pairs(views) do
    local ok, update = pcall(view.poll, view)
    if not ok then
      api.nvim_buf_delete(buf, { force = true })
      vim.notify(tostring(update), vim.log.levels.ERROR)
    else
      apply(buf, update)
    end
  end
end

local function init(start)
  local function open()
    local previous = api.nvim_get_current_buf()
    local view = start(vim.fn.getcwd())
    local buf = api.nvim_create_buf(false, true)
    views[buf] = view
    api.nvim_create_autocmd("BufWipeout", {
      buffer = buf,
      once = true,
      callback = function()
        views[buf] = nil
        view:close()
      end,
    })
    vim.bo[buf].bufhidden = "wipe"
    vim.bo[buf].modifiable = false
    vim.bo[buf].filetype = "majjit"
    for _, key in ipairs({ "l", "h", "H", "<S-Left>", "<Tab>", "@" }) do
      vim.keymap.set("n", key, function()
        apply(buf, view:key(vim.fn.line("."), key))
      end, { buffer = buf, nowait = true })
    end
    vim.keymap.set("n", "q", function()
      if api.nvim_buf_is_valid(previous) then
        api.nvim_set_current_buf(previous)
      else
        api.nvim_buf_delete(buf, { force = true })
      end
    end, { buffer = buf })
    api.nvim_set_current_buf(buf)
  end
  return { open = open }
end

return { init = init, wake = vim.schedule_wrap(wake) }
