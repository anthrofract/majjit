local tree = require("majjit.difftastic.tree")

local function files(paths)
    local result = {}
    for _, path in ipairs(paths) do
        table.insert(result, { path = path, status = "changed", additions = 1, deletions = 0 })
    end
    return result
end

describe("tree.render", function()
    local state

    before_each(function()
        local plugin = require("majjit.difftastic")
        plugin.setup()
        state = { files = {}, target = "@", config = plugin.config }
        tree.open(state)
    end)

    after_each(function()
        pcall(vim.api.nvim_win_close, state.tree_win, true)
    end)

    it("repopulates after an empty result without leftover lines", function()
        state.files = files({ "a.txt" })
        tree.render(state)
        state.files = {}
        tree.render(state)
        assert.are.equal(tree.header_lines, vim.api.nvim_buf_line_count(state.tree_buf))

        state.files = files({ "a.txt", "b.txt" })
        tree.render(state)
        assert.are.equal(tree.header_lines + 2, vim.api.nvim_buf_line_count(state.tree_buf))
        assert.are.same({ 1, 2 }, state.visible)
    end)

    it("fits visible display columns including the header after a refresh", function()
        state.files = files({ "src/結果.lua" })
        tree.render(state)
        local line = vim.api.nvim_buf_get_lines(state.tree_buf, -2, -1, false)[1]
        assert.are.equal(vim.fn.strdisplaywidth(line) + 1, vim.api.nvim_win_get_width(state.tree_win))

        state.files = {}
        state.target = "fork_point(trunk()|@)..@"
        tree.render(state)
        assert.are.equal(#("Revset  " .. state.target) + 1, vim.api.nvim_win_get_width(state.tree_win))

        state.target = { from = "abc", to = "@" }
        tree.render(state)
        assert.are.equal("Range  abc → @", vim.api.nvim_buf_get_lines(state.tree_buf, 1, 2, false)[1])
    end)

    it("keeps both sides of a file-to-directory replacement navigable", function()
        state.files = files({ "a", "a/b\nc", "other" })
        state.files[2].moved_from = "x\ny"
        tree.render(state)
        assert.are.same({ 2, 1, 3 }, state.visible)
        assert.are.equal(1, state.tree:get_node("a").file_idx)
        assert.is_true(state.tree:get_node("a/"):is_expanded())
        assert.are.equal(2, state.tree:get_node("a/b\nc").file_idx)
    end)

    it("keeps collapsed directories and the cursor node when lines shift", function()
        state.files = files({ "dir/x.lua", "dir/y.lua", "z.lua" })
        tree.render(state)
        state.tree:get_node("dir/"):collapse()
        state.tree:render()
        local _, z_line = state.tree:get_node("z.lua")
        vim.api.nvim_win_set_cursor(state.tree_win, { z_line, 0 })

        state.files = files({ "a.lua", "dir/x.lua", "dir/y.lua", "z.lua" })
        tree.render(state)

        assert.are.same({ 1, 4 }, state.visible)
        local _, new_z_line = state.tree:get_node("z.lua")
        assert.are.equal(z_line + 1, new_z_line)
        assert.are.equal(new_z_line, vim.api.nvim_win_get_cursor(state.tree_win)[1])
    end)
end)
