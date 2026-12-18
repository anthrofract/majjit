local M = {}

local SHARED_MAPS = { "next_file", "prev_file", "close", "toggle_layout" }
local DIFF_MAPS = { "next_file", "prev_file", "close", "toggle_layout", "next_hunk", "prev_hunk", "goto_file" }

local function expand_leaders(lhs)
    local leader = vim.g.mapleader
    local localleader = vim.g.maplocalleader
    lhs = lhs:gsub("<[Ll]eader>", function() return leader and leader ~= "" and leader or "\\" end)
    lhs = lhs:gsub(
        "<[Ll]ocal[Ll]eader>",
        function() return localleader and localleader ~= "" and localleader or "\\" end
    )
    return lhs
end

function M.setup(state, actions, tree)
    local keys = state.config.keymaps
    local function map(buf, key, action)
        if key then vim.keymap.set("n", key, action, { buffer = buf }) end
    end

    for _, name in ipairs(SHARED_MAPS) do
        map(state.tree_buf, keys[name], actions[name])
    end
    for _, buf in ipairs({ state.left_buf, state.right_scratch_buf }) do
        for _, name in ipairs(DIFF_MAPS) do
            map(buf, keys[name], actions[name])
        end
    end

    local function select_node(line)
        local idx = tree.select(state, line)
        if idx then actions.show_file(idx) end
    end
    map(state.tree_buf, keys.select, select_node)
    map(state.tree_buf, "<LeftRelease>", function()
        local mouse = vim.fn.getmousepos()
        if mouse.winid ~= state.tree_win or mouse.line <= tree.header_lines then return end
        -- Clicks below the tree report the last line
        if vim.fn.screenpos(mouse.winid, mouse.line, mouse.column).row == mouse.screenrow then
            select_node(mouse.line)
        end
    end)
end

--- Borrow buffer-local diff keymaps on a real file buffer, saving any existing ones.
function M.attach(state, buf, actions)
    M.detach(state)
    if not buf or not vim.api.nvim_buf_is_valid(buf) then return end

    local keys = state.config.keymaps
    local entries = {}
    vim.api.nvim_buf_call(buf, function()
        for _, name in ipairs(DIFF_MAPS) do
            local key = keys[name]
            if key then
                local lhs = expand_leaders(key)
                local prev = vim.fn.maparg(lhs, "n", false, true)
                local saved = (prev and prev.buffer == 1) and prev or nil
                local action = actions[name]
                vim.keymap.set("n", lhs, action, { buffer = buf })
                entries[#entries + 1] = { lhs = lhs, callback = action, prev = saved }
            end
        end
    end)
    state.borrowed_maps = { buf = buf, entries = entries }
end

--- Restore any borrowed buffer-local keymaps on the real file buffer.
function M.detach(state)
    local borrowed = state.borrowed_maps
    state.borrowed_maps = nil
    if not borrowed or not vim.api.nvim_buf_is_valid(borrowed.buf) then return end

    vim.api.nvim_buf_call(borrowed.buf, function()
        for i = #borrowed.entries, 1, -1 do
            local entry = borrowed.entries[i]
            local cur = vim.fn.maparg(entry.lhs, "n", false, true)
            if cur and cur.buffer == 1 and cur.callback == entry.callback then
                pcall(vim.keymap.del, "n", entry.lhs, { buffer = borrowed.buf })
                if entry.prev then pcall(vim.fn.mapset, "n", false, entry.prev) end
            end
        end
    end)
end

return M
