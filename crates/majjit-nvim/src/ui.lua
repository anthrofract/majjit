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
  local win = vim.fn.bufwinid(buf)
  if text.cursor and win ~= -1 then
    api.nvim_win_set_cursor(win, { text.cursor, 0 })
  end
end

local function wake()
  for buf, view in pairs(views) do
    local ok, log = pcall(view.poll, view)
    if not ok then
      api.nvim_buf_delete(buf, { force = true })
      vim.notify(tostring(log), vim.log.levels.ERROR)
    elseif log then
      draw(buf, log)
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
