local api = vim.api
local plugin = require("majjit.difftastic")

local function jj(cwd, ...)
    local result = vim.system({ "jj", ... }, { cwd = cwd }):wait()
    assert.equals(0, result.code, result.stderr)
end

describe("diff view", function()
    local root, cwd

    before_each(function()
        cwd, root = vim.fn.getcwd(), vim.fn.tempname()
        jj(cwd, "git", "init", "--no-colocate", root)
        vim.cmd.cd(root)
        vim.fn.writefile({ "one", "two" }, "a file.lua")
        vim.fn.writefile({ "three" }, "b.lua")
        jj(root, "status")
        plugin.setup({ keymaps = { close = false, next_file = "X" } })
    end)

    after_each(function()
        plugin.close()
        vim.cmd("tabonly!")
        vim.cmd("enew!")
        local prefix = vim.fs.normalize(root) .. "/"
        for _, buf in ipairs(api.nvim_list_bufs()) do
            if api.nvim_buf_is_valid(buf) and vim.startswith(vim.fs.normalize(api.nvim_buf_get_name(buf)), prefix) then
                pcall(api.nvim_buf_delete, buf, { force = true })
            end
        end
        vim.cmd.cd(cwd)
        vim.fn.delete(root, "rf")
    end)

    local function open(layout, file, line, side)
        plugin.open("@", { layout = layout, file = file, line = line, side = side })
        local state = plugin.state
        assert.is_true(vim.wait(3000, function() return state.displayed ~= nil end))
        return state
    end

    it("loads inline syntax and structural byte ranges without disturbing the open diff", function()
        vim.fn.writefile({ 'local x = #"café" + 1' }, "example.lua")
        jj(root, "new")
        vim.fn.writefile({ 'local x = #"café" + 20' }, "example.lua")
        vim.fn.writefile({ "other" }, "other.txt")
        jj(root, "status")
        local state = open("inline", "other.txt")
        local win = api.nvim_get_current_win()
        local result, err
        plugin.inline("@", { file = "example.lua", cwd = root }, function(value, failure)
            result, err = value, failure
        end)
        assert.is_true(vim.wait(3000, function() return result ~= nil or err ~= nil end))
        assert.is_nil(err)
        assert.equals(win, api.nvim_get_current_win())
        assert.equals("other.txt", state.displayed.path)
        assert.equals("other", api.nvim_get_current_line())
        local rows = result.hunks[1]
        local function highlighted(row, group)
            for _, span in ipairs(row.highlights) do
                if span.hl_group == group then return row.text:sub(span.start_col + 1, span.end_col) end
            end
        end
        assert.equals("1", highlighted(rows[1], "@number.lua"))
        assert.equals("1", highlighted(rows[1], "DifftRemoved"))
        assert.equals("20", highlighted(rows[2], "@number.lua"))
        assert.equals("20", highlighted(rows[2], "DifftAdded"))
    end)

    it("opens the requested workspace path and keeps the rest of the diff navigable", function()
        vim.fn.mkdir("src")
        vim.fn.writefile({ "nested" }, "src/a file.lua")
        jj(root, "status")
        vim.cmd.cd("src")
        local state = open("inline", "a file.lua")
        assert.equals("a file.lua", state.displayed.path)
        local line = api.nvim_win_get_cursor(state.tree_win)[1]
        assert.equals("a file.lua", state.tree:get_node(line).path)
        plugin.next_file()
        assert.is_true(vim.wait(3000, function() return state.displayed and state.displayed.path == "b.lua" end))
    end)

    it(
        "opens the first file if the requested path is absent",
        function()
            assert.equals("a file.lua", open("split", "missing.lua").displayed.path)
        end
    )

    it("finds a new source line after inline removals", function()
        jj(root, "new")
        vim.fn.writefile({ "updated", "two" }, "a file.lua")
        jj(root, "status")
        local state = open("inline", "a file.lua", 2)
        assert.is_true(vim.wait(3000, function() return not state.displayed.preview end))
        assert.equals("two", api.nvim_get_current_line())
    end)

    it("focuses a deleted line on the old side of a split", function()
        jj(root, "new")
        vim.fn.delete("a file.lua")
        jj(root, "status")
        local state = open("split", "a file.lua", 2, "old")
        assert.is_true(vim.wait(3000, function() return not state.displayed.preview end))
        assert.equals(state.left_win, api.nvim_get_current_win())
        assert.equals("two", api.nvim_get_current_line())
    end)

    it("uses the first hunk when the source line is absent", function()
        jj(root, "new")
        vim.fn.writefile({ "one", "two", "three" }, "a file.lua")
        jj(root, "status")
        local state = open("inline", "a file.lua", 4)
        assert.is_true(vim.wait(3000, function() return not state.displayed.preview end))
        assert.equals("three", api.nvim_get_current_line())
    end)

    it("wraps in display order with custom bindings and closes the last tab's view", function()
        local wrap, column = vim.wo.wrap, vim.wo.statuscolumn
        local state = open("split")
        assert.is_false(vim.wo[state.left_win].wrap)
        assert.is_false(vim.wo[state.right_win].wrap)
        api.nvim_set_current_win(state.tree_win)
        assert.equals("", vim.fn.maparg("q", "n"))
        vim.cmd("normal X")
        assert.equals("b.lua", state.files[state.current_file_idx].path)
        vim.cmd("normal X")
        assert.equals("a file.lua", state.files[state.current_file_idx].path)
        vim.cmd.tabonly()
        plugin.close()
        assert.equals(1, #api.nvim_list_wins())
        assert.equals("", vim.bo.buftype)
        assert.equals(wrap, vim.wo.wrap)
        assert.equals(column, vim.wo.statuscolumn)
        assert.is_false(vim.wo.scrollbind)
        assert.is_true(api.nvim_buf_is_valid(state.right_buf))
        assert.is_false(api.nvim_buf_is_valid(state.right_scratch_buf))
    end)

    it("closes diff panes without closing unrelated splits", function()
        local state = open("inline")
        api.nvim_set_current_win(state.right_win)
        vim.cmd.new()
        local other = api.nvim_get_current_win()
        plugin.close()
        assert.is_true(api.nvim_win_is_valid(other))
        assert.is_false(api.nvim_buf_is_valid(state.right_scratch_buf))
        assert.is_false(api.nvim_buf_is_valid(state.left_buf))
        assert.equals("a file.lua", open("inline").displayed.path)
    end)

    it("retains the last real line across inline and split layouts", function()
        jj(root, "new")
        vim.fn.writefile({ "one", "updated" }, "a file.lua")
        jj(root, "status")
        local state = open("inline")
        assert.is_true(vim.wait(3000, function() return not state.displayed.preview end))
        api.nvim_set_current_win(state.right_win)
        vim.cmd("normal! G")
        assert.equals("updated", api.nvim_get_current_line())
        plugin.toggle_layout()
        assert.equals("updated", api.nvim_get_current_line())
        assert.equals(2, api.nvim_win_get_cursor(0)[1])
    end)

    it("keeps the editable file and cursor when navigating from inline after a snapshot", function()
        local state = open("inline")
        vim.fn.writefile({ "one", "new line" }, "a file.lua")
        jj(root, "status")
        assert.is_true(vim.wait(
            3000,
            function()
                return api.nvim_buf_get_lines(state.right_buf, 1, 2, false)[1] == "new line"
            end
        ))
        api.nvim_set_current_win(state.right_win)
        api.nvim_win_set_cursor(state.right_win, { 2, 3 })
        vim.cmd("normal gf")
        assert.equals("a file.lua", vim.fn.expand("%:t"))
        assert.same({ 2, 3 }, api.nvim_win_get_cursor(0))
        assert.is_true(vim.bo.modifiable)
        assert.is_false(api.nvim_buf_is_valid(state.left_buf))
    end)

    it("releases the hidden pane and real-buffer marks when the user manually closes the tree", function()
        local state = open("inline")
        local real_buf = state.right_buf
        api.nvim_win_close(state.tree_win, false)
        assert.is_true(vim.wait(1000, function() return not api.nvim_buf_is_valid(state.left_buf) end))
        assert.is_false(api.nvim_buf_is_valid(state.right_scratch_buf))
        assert.is_true(api.nvim_buf_is_valid(real_buf))
        assert.equals(1, #api.nvim_list_tabpages())
        assert.same({}, api.nvim_buf_get_extmarks(real_buf, -1, 0, -1, {}))
    end)

    it("opens real editable buffers for working-copy diffs and scratch buffers for older revisions", function()
        jj(root, "new")
        vim.fn.writefile({ "one", "edited" }, "a file.lua")
        jj(root, "status")

        local state = open("split", "a file.lua")
        assert.is_true(state.right_is_real)
        assert.equals("", vim.bo[state.right_buf].buftype)
        assert.is_true(vim.bo[state.right_buf].modifiable)
        assert.equals(vim.fs.normalize(root .. "/a file.lua"), vim.fs.normalize(api.nvim_buf_get_name(state.right_buf)))
        plugin.close()

        plugin.open("@-", { layout = "split", file = "a file.lua" })
        state = plugin.state
        assert.is_true(vim.wait(3000, function() return state.displayed ~= nil end))
        assert.is_false(state.right_is_real)
        assert.equals("nofile", vim.bo[state.right_buf].buftype)
        assert.is_false(vim.bo[state.right_buf].modifiable)
        plugin.close()

        -- Deleted files stay on a scratch buffer even when diffing @
        vim.fn.delete("b.lua")
        jj(root, "status")
        state = open("split", "b.lua")
        assert.is_false(state.right_is_real)
        assert.equals("nofile", vim.bo[state.right_buf].buftype)
    end)

    it("reuses an already-open modified buffer, suspends decorations across tabs, and restores keymaps", function()
        jj(root, "new")
        vim.fn.writefile({ "one", "committed" }, "a file.lua")
        jj(root, "status")

        vim.cmd.edit({ args = { root .. "/a file.lua" }, magic = { file = false } })
        local real_buf = api.nvim_get_current_buf()
        local original_tab = api.nvim_get_current_tabpage()
        local existing_q_ran = false
        vim.keymap.set("n", "q", function() existing_q_ran = true end, { buffer = real_buf })
        api.nvim_buf_set_lines(real_buf, 1, 2, false, { "unsaved edit" })
        assert.is_true(vim.bo[real_buf].modified)

        plugin.setup({ keymaps = { close = "q", toggle_layout = "<localleader>i" } })
        local state = open("split", "a file.lua")
        assert.equals(real_buf, state.right_buf)
        assert.is_true(vim.bo[real_buf].modified)
        assert.same({ "one", "unsaved edit" }, api.nvim_buf_get_lines(real_buf, 0, -1, false))
        assert.same({ "one", "unsaved edit" }, state.displayed.right)

        -- Normal-mode `i` is not blocked and `<Tab>` is not mapped
        api.nvim_set_current_win(state.right_win)
        assert.equals("", vim.fn.maparg("i", "n"))
        assert.equals("", vim.fn.maparg("<Tab>", "n"))
        assert.is_truthy(vim.fn.maparg("q", "n", false, true).callback)

        -- Leaving the diff tab clears decorations and restores the original `q` map
        api.nvim_set_current_tabpage(original_tab)
        assert.same({}, api.nvim_buf_get_extmarks(real_buf, -1, 0, -1, {}))
        vim.cmd("normal q")
        assert.is_true(existing_q_ran)

        -- Returning to the diff tab restores decorations and borrowed keymaps
        api.nvim_set_current_tabpage(state.diff_tabpage)
        assert.is_true(#api.nvim_buf_get_extmarks(real_buf, -1, 0, -1, {}) > 0)
        vim.cmd("normal \\i")
        assert.is_nil(state.left_win)
        assert.equals(real_buf, state.right_buf)

        -- Closing restores original keymaps and preserves unsaved buffer edits
        plugin.close()
        assert.is_true(api.nvim_buf_is_valid(real_buf))
        assert.is_true(vim.bo[real_buf].modified)
        assert.same({ "one", "unsaved edit" }, api.nvim_buf_get_lines(real_buf, 0, -1, false))
        assert.same({}, api.nvim_buf_get_extmarks(real_buf, -1, 0, -1, {}))
        existing_q_ran = false
        vim.cmd("normal q")
        assert.is_true(existing_q_ran)
    end)

    it("refreshes diff highlights continuously as the real buffer is edited in split and inline modes", function()
        jj(root, "new")
        vim.fn.writefile({ "one", "two", "three" }, "a file.lua")
        jj(root, "status")

        local state = open("split", "a file.lua")
        local real_buf = state.right_buf
        api.nvim_set_current_win(state.right_win)
        api.nvim_win_set_cursor(state.right_win, { 2, 0 })

        -- Edit in split mode without saving or snapshotting jj
        api.nvim_buf_set_lines(real_buf, 1, 2, false, { "live-one", "live-two" })
        vim.api.nvim_exec_autocmds("TextChanged", { buffer = real_buf })
        assert.is_true(vim.wait(
            3000,
            function()
                return state.displayed
                    and state.displayed.right[2] == "live-one"
                    and state.displayed.right[3] == "live-two"
            end
        ))
        assert.same({ 2, 0 }, api.nvim_win_get_cursor(state.right_win))

        -- Toggle to inline mode and edit again; deleted lines appear as virt_lines
        plugin.toggle_layout()
        assert.is_nil(state.left_win)
        assert.equals(real_buf, state.right_buf)
        api.nvim_buf_set_lines(real_buf, 0, -1, false, { "one", "replaced" })
        vim.api.nvim_exec_autocmds("TextChanged", { buffer = real_buf })
        assert.is_true(vim.wait(
            3000,
            function()
                return state.displayed and state.displayed.right[2] == "replaced" and #state.displayed.right == 2
            end
        ))
        local has_virt = false
        for _, mark in ipairs(api.nvim_buf_get_extmarks(real_buf, -1, 0, -1, { details = true })) do
            if mark[4].virt_lines then has_virt = true end
        end
        assert.is_true(has_virt)
    end)

    it("detaches marks and keymaps when switching between real files without losing unsaved edits", function()
        jj(root, "new")
        vim.fn.writefile({ "one", "edited a" }, "a file.lua")
        vim.fn.writefile({ "three", "edited b" }, "b.lua")
        jj(root, "status")

        plugin.setup({ keymaps = { close = "q", next_file = "]f", toggle_layout = "<localleader>i" } })
        local state = open("split", "a file.lua")
        local buf_a = state.right_buf
        api.nvim_buf_set_lines(buf_a, 1, 2, false, { "unsaved a" })

        plugin.next_file()
        assert.is_true(vim.wait(3000, function() return state.displayed and state.displayed.path == "b.lua" end))
        assert.are_not.equal(buf_a, state.right_buf)
        assert.is_true(api.nvim_buf_is_valid(buf_a))
        assert.is_true(vim.bo[buf_a].modified)
        assert.same({}, api.nvim_buf_get_extmarks(buf_a, -1, 0, -1, {}))
        api.nvim_buf_call(buf_a, function() assert.equals("", vim.fn.maparg("q", "n")) end)
    end)

    it("keeps the live range across file navigation and snapshots", function()
        jj(root, "new")
        vim.fn.writefile({ "one", "changed" }, "a file.lua")
        vim.fn.writefile({ "four" }, "b.lua")
        jj(root, "status")

        plugin.open({ from = "@-", to = "@" }, { layout = "split", file = "a file.lua", line = 2 })
        local state = plugin.state
        assert.is_true(vim.wait(3000, function() return state.displayed ~= nil end))
        assert.is_true(state.right_is_real)
        assert.same({ "one", "two" }, state.displayed.left)
        assert.same({ "one", "changed" }, state.displayed.right)

        plugin.next_file()
        assert.is_true(vim.wait(3000, function() return state.displayed and state.displayed.path == "b.lua" end))
        vim.fn.writefile({ "five" }, "c.lua")
        jj(root, "status")
        assert.is_true(vim.wait(3000, function() return state.tree:get_node("c.lua") ~= nil end))
        assert.equals("Range  @- → @", api.nvim_buf_get_lines(state.tree_buf, 1, 2, false)[1])
        assert.equals("b.lua", state.displayed.path)
    end)
end)
