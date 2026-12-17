-- Leave one of Difftastic's four tool slots for the file opened by the user
local preload_limit = 3

return function(root)
  local ok, difft = pcall(require, "difftastic-nvim")
  local inline = ok and difft.inline
  local active = {}
  local queue, next_file = {}, 1
  local pump

  local function start(file)
    active[file] = inline(file.commit, { cwd = root, file = file.path }, function(result, err)
      active[file] = nil
      if result then
        file.hunks = result.hunks
        if result.message then
          file.hunks = { { { text = result.message, highlights = {} } } }
        end
      end
      if file.reply then
        file.reply(file.hunks, err)
        file.reply = nil
      end
      pump()
    end)
  end

  pump = function()
    while next_file <= #queue and vim.tbl_count(active) < preload_limit do
      local file = queue[next_file]
      next_file = next_file + 1
      if not file.hunks and not active[file] then
        start(file)
      end
    end
  end

  local function preload(files)
    if not inline then
      return
    end
    queue, next_file = files, 1
    local keep = {}
    for _, file in ipairs(files) do
      if active[file] then
        keep[file] = true
      end
    end
    for file, cancel in pairs(active) do
      if not keep[file] then
        cancel()
        active[file] = nil
      end
    end
    pump()
  end

  -- An explicit request joins a preload or bypasses the background queue
  local function load(file, reply)
    if not inline then
      reply(nil, "Inline diffs require difftastic.nvim with inline() support")
    elseif file.hunks then
      reply(file.hunks)
    else
      file.reply = reply
      if not active[file] then
        start(file)
      end
    end
  end

  return preload, load
end
