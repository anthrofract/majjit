--- Tests for diff rendering, syntax highlighting and hunk navigation
local diff = require("majjit.difftastic.diff")

describe("diff", function()
    local left_win
    local left_buf
    local right_win
    local right_buf
    local config = { highlight_mode = "treesitter" }

    before_each(function()
        vim.cmd("enew")
        left_win = vim.api.nvim_get_current_win()
        left_buf = vim.api.nvim_get_current_buf()

        vim.cmd("vnew")
        right_win = vim.api.nvim_get_current_win()
        right_buf = vim.api.nvim_get_current_buf()
    end)

    after_each(function()
        vim.api.nvim_win_set_hl_ns(right_win, -1)
        vim.cmd("only")
        pcall(vim.api.nvim_buf_delete, left_buf, { force = true })
        pcall(vim.api.nvim_buf_delete, right_buf, { force = true })
    end)

    local function split_state()
        return {
            left_win = left_win,
            left_buf = left_buf,
            right_win = right_win,
            right_buf = right_buf,
            config = config,
        }
    end

    local function inline_state()
        return { left_buf = left_buf, right_win = right_win, right_buf = right_buf, config = config }
    end

    local function is_line_mark(mark, kind)
        return mark[4].hl_group == "Difft" .. kind .. "Line"
    end

    --- Sign, line and emphasized span highlights on 0-based `line` of `buf`.
    local function marks(buf, line)
        local found = {}
        for _, mark in ipairs(vim.api.nvim_buf_get_extmarks(buf, -1, { line, 0 }, { line, -1 }, { details = true })) do
            local detail = mark[4]
            if detail.sign_hl_group then found.sign = detail.sign_hl_group end
            if detail.hl_eol then found.line = detail.hl_group end
            if detail.hl_group == "DifftAdded" or detail.hl_group == "DifftRemoved" then
                found.span = { mark[3], detail.end_col }
            end
        end
        return found
    end

    describe("render", function()
        it("renders an appended phrase more strongly than the unchanged prefix", function()
            local api = vim.api
            api.nvim__inspect_cell(1, 0, 0) -- Enable highlight inspection before defining colors
            local ns = api.nvim_create_namespace("difft-test-colors")
            api.nvim_set_hl(ns, "TestCodeBlock", { bg = "#101010" })
            api.nvim_set_hl(ns, "DifftAddedLine", { bg = "#203020" })
            api.nvim_set_hl(ns, "DifftAdded", { bg = "#408040" })
            api.nvim_win_set_hl_ns(right_win, ns)
            local old = "        -- commands: open with :Difft"
            local new = old .. " and close with :DifftClose"
            local file = {
                path = "README.md",
                language = "Text",
                left = { old },
                right = { new },
                aligned_lines = { { 0, 0 } },
                removed = { [0] = { { start = 0, ["end"] = #old } } },
                added = { [0] = { { start = 0, ["end"] = #new } } },
            }
            local function background(row, col)
                local pos = vim.fn.screenpos(right_win, row, col)
                return api.nvim__inspect_cell(1, pos.row - 1, pos.col - 1)[2].background
            end

            for _, inline in ipairs({ false, true }) do
                diff.render(inline and inline_state() or split_state(), file)
                api.nvim_buf_set_extmark(right_buf, ns, 0, 0, {
                    end_col = #new,
                    hl_group = "TestCodeBlock",
                    priority = 140,
                })
                vim.cmd("redraw!")
                assert.equals(0x203020, background(1, #old))
                assert.equals(0x408040, background(1, #old + 2))
                assert.equals(0x408040, background(1, #new))
            end
        end)

        it("emphasizes changed words only when part of the line stays unchanged", function()
            for _, case in ipairs({
                -- Partial spans are shown as reported
                { old = "local old_value = 1", new = "local new_value = 1", spans = { { 6, 15 } }, span = { 6, 15 } },
                -- Fully changed lines are narrowed to their changed words
                { old = "local old = 1", new = "local new = 1", spans = { { 0, 13 } }, span = { 6, 9 } },
                -- Lines without unchanged words keep only the line highlight
                { old = "old_value", new = "new_value", spans = { { 0, 9 } } },
                { old = "foo bar", new = "baz qux", spans = { { 0, 3 }, { 4, 7 } } },
            }) do
                local spans = vim.tbl_map(
                    function(span)
                        return { start = span[1], ["end"] = span[2] }
                    end,
                    case.spans
                )
                local file = {
                    path = "a.txt",
                    language = "Text",
                    left = { case.old },
                    right = { case.new },
                    aligned_lines = { { 0, 0 } },
                    removed = { [0] = spans },
                    added = { [0] = vim.deepcopy(spans) },
                }
                local original = vim.deepcopy(file)

                diff.render(split_state(), file)

                assert.same({ sign = "DiffRemoved", line = "DifftRemovedLine", span = case.span }, marks(left_buf, 0))
                assert.same({ sign = "DiffAdded", line = "DifftAddedLine", span = case.span }, marks(right_buf, 0))
                assert.same(original, file)
            end
        end)

        it("renders diffs with more lines than Neovim's auxiliary stack can reference at once", function()
            local row_count = 8100
            local left, right, aligned, removed, added = {}, {}, {}, {}, {}

            for i = 1, row_count do
                left[i] = "old line " .. i
                right[i] = "new line " .. i
                aligned[i] = { i - 1, i - 1 }
                removed[i - 1] = { { start = 0, ["end"] = #left[i] } }
                added[i - 1] = { { start = 0, ["end"] = #right[i] } }
            end

            local file = {
                path = "large.lua",
                language = "Lua",
                left = left,
                right = right,
                aligned_lines = aligned,
                removed = removed,
                added = added,
            }

            assert.has_no.errors(function()
                diff.render(split_state(), file)
            end)
            assert.equals(row_count, vim.api.nvim_buf_line_count(left_buf))
            assert.equals(row_count, vim.api.nvim_buf_line_count(right_buf))
        end)

        it("marks both versions of a one-sided edit but emphasizes only the changed tokens", function()
            local file = {
                path = "a.txt",
                language = "Text",
                left = { "foo(a, b)", "same", "foo(a)" },
                right = { "foo(a)", "same", "foo(a, b)" },
                aligned_lines = { { 0, 0 }, { 1, 1 }, { 2, 2 } },
                removed = { [0] = { { start = 5, ["end"] = 8 } } },
                added = { [2] = { { start = 5, ["end"] = 8 } } },
            }
            diff.render(split_state(), file)
            assert.same({ sign = "DiffRemoved", line = "DifftRemovedLine", span = { 5, 8 } }, marks(left_buf, 0))
            assert.same({ sign = "DiffAdded", line = "DifftAddedLine" }, marks(right_buf, 0))
            assert.same({}, marks(right_buf, 1))
            assert.same({ sign = "DiffRemoved", line = "DifftRemovedLine" }, marks(left_buf, 2))
            assert.same({ sign = "DiffAdded", line = "DifftAddedLine", span = { 5, 8 } }, marks(right_buf, 2))

            diff.render(inline_state(), file)
            assert.same({ "foo(a)", "same", "foo(a, b)" }, vim.api.nvim_buf_get_lines(right_buf, 0, -1, false))
            assert.same({ sign = "DiffAdded", line = "DifftAddedLine" }, marks(right_buf, 0))
            assert.same({}, marks(right_buf, 1))
            assert.same({ sign = "DiffAdded", line = "DifftAddedLine", span = { 5, 8 } }, marks(right_buf, 2))
            local vlines = {}
            for _, mark in ipairs(vim.api.nvim_buf_get_extmarks(right_buf, -1, 0, -1, { details = true })) do
                if mark[4].virt_lines then vlines[mark[2]] = mark[4].virt_lines end
            end
            assert.is_truthy(vlines[0])
            assert.is_truthy(vlines[2])
        end)

        it("keeps both panes on the same old line when lines are inserted above", function()
            local state = split_state()
            local old_file = {
                path = "a.lua",
                language = "Lua",
                left = { "a", "b", "c" },
                right = { "a", "b", "c" },
                aligned_lines = { { 0, 0 }, { 1, 1 }, { 2, 2 } },
                removed = {},
                added = {},
            }
            local new_file = {
                path = "a.lua",
                language = "Lua",
                left = { "a", "b", "c" },
                right = { "x", "a", "b", "c" },
                aligned_lines = { { nil, 0 }, { 0, 1 }, { 1, 2 }, { 2, 3 } },
                removed = {},
                added = { [0] = { { start = 0, ["end"] = 1 } } },
            }

            diff.render(state, old_file)
            vim.api.nvim_win_set_cursor(left_win, { 3, 0 })
            vim.api.nvim_win_set_cursor(right_win, { 3, 0 })
            diff.refresh(state, old_file, new_file)

            assert.same({ 3, 0 }, vim.api.nvim_win_get_cursor(left_win))
            assert.same({ 4, 0 }, vim.api.nvim_win_get_cursor(right_win))
            assert.same({ "a", "b", "c" }, vim.api.nvim_buf_get_lines(left_buf, 0, -1, false))
            local fillers = vim.api.nvim_buf_get_extmarks(left_buf, -1, { 0, 0 }, { 0, 0 }, { details = true })
            assert.equals(1, #fillers[1][4].virt_lines)
            assert.is_true(fillers[1][4].virt_lines_above)
        end)

        it("follows the active source line when the structural diff realigns a preview", function()
            local state = split_state()
            local preview = {
                path = "a.txt",
                language = "Text",
                preview = true,
                left = { "old", "tail" },
                right = { "new", "tail" },
                aligned_lines = { { 0, 0 }, { 1, 1 } },
                removed = {},
                added = {},
            }
            local final = {
                path = "a.txt",
                language = "Text",
                left = { "old", "tail" },
                right = { "new", "tail" },
                aligned_lines = { { 0 }, { nil, 0 }, { 1, 1 } },
                removed = {},
                added = {},
            }
            for _, win in ipairs({ left_win, right_win }) do
                vim.api.nvim_set_current_win(win)
                diff.render(state, preview)
                diff.refresh(state, preview, final)
                assert.equals(win == left_win and "old" or "new", vim.api.nvim_get_current_line())
                assert.same({ 1, 0 }, vim.api.nvim_win_get_cursor(left_win))
                assert.same({ 1, 0 }, vim.api.nvim_win_get_cursor(right_win))
            end
        end)

        it("decorates a real buffer without modifying its lines or modifiable flag", function()
            vim.api.nvim_buf_set_lines(right_buf, 0, -1, false, { "keep", "changed" })
            vim.bo[right_buf].modifiable = true
            local file = {
                path = "a.lua",
                language = "Lua",
                left = { "keep", "old1", "old2" },
                right = { "keep", "changed" },
                aligned_lines = { { 0, 0 }, { 1, 1 }, { 2, nil } },
                removed = { [1] = { { start = 0, ["end"] = 4 } }, [2] = { { start = 0, ["end"] = 4 } } },
                added = { [1] = { { start = 0, ["end"] = 7 } } },
            }

            for _, state in ipairs({ split_state(), inline_state() }) do
                state.right_is_real = true
                diff.render(state, file)
                assert.is_true(vim.bo[right_buf].modifiable)
                assert.same({ "keep", "changed" }, vim.api.nvim_buf_get_lines(right_buf, 0, -1, false))
                assert.same({ sign = "DiffAdded", line = "DifftAddedLine" }, marks(right_buf, 1))
                diff.clear_marks(right_buf)
                assert.same({}, vim.api.nvim_buf_get_extmarks(right_buf, -1, 0, -1, {}))
            end
        end)

        it("clears diff marks and hunks when there are no changes", function()
            local state = split_state()
            diff.render(state, {
                language = "Lua",
                left = {},
                right = { "x" },
                aligned_lines = { { nil, 0 } },
                removed = {},
                added = { [0] = { { start = 0, ["end"] = 1 } } },
            })

            diff.render(state, nil)

            assert.is_false(diff.next_hunk(state))
            for _, buf in ipairs({ left_buf, right_buf }) do
                assert.same({ "No changes" }, vim.api.nvim_buf_get_lines(buf, 0, -1, false))
                assert.same({}, vim.api.nvim_buf_get_extmarks(buf, -1, 0, -1, {}))
            end
        end)

        describe("split syntax", function()
            local function file(path, language, old, new)
                return {
                    path = path,
                    language = language,
                    left = { old },
                    right = { new },
                    aligned_lines = { { 0, 0 } },
                    removed = { [0] = { { start = 0, ["end"] = #old } } },
                    added = { [0] = { { start = 0, ["end"] = #new } } },
                }
            end

            local lua_file = file("a.lua", "Lua", "local x = 1", "local x = 2")

            --- Parser languages highlighting the first line of `buf`.
            local function highlighted_langs(buf)
                local langs = {}
                for _, capture in ipairs(vim.treesitter.get_captures(buf, 0)) do
                    langs[capture.lang] = true
                end
                return langs
            end

            it("highlights both panes with the parser for a filetype of a different name", function()
                vim.filetype.add({ extension = { difftastictest = "difftastictest" } })
                vim.treesitter.language.register("lua", "difftastictest")
                local state = split_state()
                diff.render(state, file("a.difftastictest", "Text", "local x = 1", "local x = 2"))

                assert.same({ lua = true }, highlighted_langs(left_buf))
                assert.same({ lua = true }, highlighted_langs(right_buf))
            end)

            it("uses the detected language when the filetype has no installed parser", function()
                vim.filetype.add({ extension = { difftalias = "difftalias" } })
                diff.render(split_state(), file("a.difftalias", "Lua", "local x = 1", "local x = 2"))
                assert.same({ lua = true }, highlighted_langs(right_buf))
            end)

            it("stops highlighting when the next file has no parser or no lines", function()
                local empty = {
                    path = "b.lua",
                    language = "Lua",
                    left = {},
                    right = {},
                    aligned_lines = {},
                    removed = {},
                    added = {},
                }
                for _, next_file in ipairs({ file("notes", "Text", "plain old", "plain new"), empty }) do
                    local state = split_state()
                    diff.render(state, lua_file)
                    assert.same({ lua = true }, highlighted_langs(right_buf))

                    diff.render(state, next_file)

                    assert.same({}, highlighted_langs(left_buf))
                    assert.same({}, highlighted_langs(right_buf))
                end
            end)
        end)

        describe("inline", function()
            --- Column spans of `group` highlights starting on 0-based `row`.
            local function spans(row, group)
                local found = {}
                for _, mark in
                    ipairs(vim.api.nvim_buf_get_extmarks(right_buf, -1, { row, 0 }, { row, -1 }, { details = true }))
                do
                    if mark[4].hl_group == group then
                        found[#found + 1] = { mark[3], mark[4].end_col }
                    end
                end
                return found
            end

            local function contexts(...)
                local aligned = {}
                for i = 1, select("#", ...) do
                    aligned[i] = { i - 1, i - 1 }
                end
                return {
                    path = "a.txt",
                    language = "Text",
                    left = { ... },
                    right = { ... },
                    aligned_lines = aligned,
                    removed = {},
                    added = {},
                }
            end

            local function stacked_file()
                return {
                    path = "a.txt",
                    language = "Text",
                    left = { "a", "x = 1", "c", "d", "g" },
                    right = { "a", "x = 2", "d", "e", "f", "g" },
                    aligned_lines = { { 0, 0 }, { 1, 1 }, { 2, nil }, { 3, 2 }, { nil, 3 }, { nil, 4 }, { 4, 5 } },
                    removed = {
                        [1] = { { start = 0, ["end"] = 5 } },
                        [2] = { { start = 0, ["end"] = 1 } },
                    },
                    added = {
                        [1] = { { start = 0, ["end"] = 5 } },
                        [3] = { { start = 0, ["end"] = 1 } },
                        [4] = { { start = 0, ["end"] = 1 } },
                    },
                }
            end

            it("joins changed words across whitespace but not unchanged text or punctuation", function()
                diff.render(inline_state(), {
                    path = "a.txt",
                    language = "Text",
                    left = { "Recording the sidebar cool, change" },
                    right = { "Recording the super cool sidebar styling change" },
                    aligned_lines = { { 0, 0 } },
                    removed = {
                        [0] = {
                            { start = 10, ["end"] = 13 },
                            { start = 22, ["end"] = 26 },
                            { start = 28, ["end"] = 34 },
                        },
                    },
                    added = {
                        [0] = {
                            { start = 10, ["end"] = 13 },
                            { start = 14, ["end"] = 19 },
                            { start = 20, ["end"] = 24 },
                        },
                    },
                })
                assert.same({ { 10, 24 } }, spans(0, "DifftAdded"))
                local vmarks = vim.api.nvim_buf_get_extmarks(right_buf, -1, { 0, 0 }, { 0, 0 }, { details = true })
                local vline
                for _, m in ipairs(vmarks) do
                    if m[4].virt_lines then vline = m[4].virt_lines[1] end
                end
                assert.is_truthy(vline)
                local removed_words = {}
                for _, chunk in ipairs(vline) do
                    if chunk[2] == "DifftRemoved" then removed_words[#removed_words + 1] = chunk[1] end
                end
                assert.same({ "the", "cool", "change" }, removed_words)
            end)

            it("renders each changed block's deletions as virtual lines above its additions", function()
                local state = inline_state()
                diff.render(state, stacked_file())

                assert.same({ "a", "x = 2", "d", "e", "f", "g" }, vim.api.nvim_buf_get_lines(right_buf, 0, -1, false))
                local markers, signs, vlines = {}, {}, {}
                for _, mark in ipairs(vim.api.nvim_buf_get_extmarks(right_buf, -1, 0, -1, { details = true })) do
                    if is_line_mark(mark, "Added") then markers[mark[2]] = "DiffAdded" end
                    if mark[4].sign_text then
                        assert.equals("┃", vim.trim(mark[4].sign_text))
                        signs[mark[2]] = mark[4].sign_hl_group
                    end
                    if mark[4].virt_lines then
                        vlines[mark[2]] = { above = mark[4].virt_lines_above, lines = mark[4].virt_lines }
                    end
                end
                assert.same({
                    [1] = "DiffAdded",
                    [3] = "DiffAdded",
                    [4] = "DiffAdded",
                }, markers)
                assert.same(markers, signs)
                assert.same({ { 4, 5 } }, spans(1, "DifftAdded"))
                assert.is_true(vlines[1].above)
                assert.equals(2, #vlines[1].lines)
                assert.same({ { left = 2, right = 2 }, { left = 5, right = 4 } }, state.hunk_positions)
            end)

            it("keeps the source numbers of both sides when stacking replacements", function()
                local hunk = diff.hunks(stacked_file(), "treesitter").hunks[1]
                local numbers = {}
                for i, row in ipairs(hunk) do
                    numbers[i] = { row.old_line, row.new_line }
                end
                assert.same({ { 1, 1 }, { 2 }, { 3 }, { nil, 2 }, { 4, 3 }, { nil, 4 }, { nil, 5 }, { 5, 6 } }, numbers)
                assert.equals("x = 1", hunk[2].text)
                assert.equals("DifftRemovedLine", hunk[2].line_hl)
                assert.equals("x = 2", hunk[4].text)
                assert.equals("DifftAddedLine", hunk[4].line_hl)
            end)

            it("merges touching context and omits the gap between separate hunks", function()
                local file = contexts()
                for i = 1, 25 do
                    file.left[i], file.right[i] = "line " .. i, "line " .. i
                    file.aligned_lines[i] = { i - 1, i - 1 }
                end
                for _, i in ipairs({ 5, 12, 20 }) do
                    file.right[i] = "changed " .. i
                    file.added[i - 1] = { { start = 0, ["end"] = 7 } }
                end
                local hunks = diff.hunks(file, "treesitter").hunks
                local ranges = {}
                for i, hunk in ipairs(hunks) do
                    ranges[i] = { hunk[1].old_line, hunk[#hunk].new_line }
                end
                assert.same({ { 2, 15 }, { 17, 23 } }, ranges)
            end)

            it("targets the nearest new line from left-side deletions, preferring the line above on ties", function()
                local state = split_state()
                diff.render(state, stacked_file())
                vim.api.nvim_set_current_win(left_win)
                assert.equals(2, diff.target_line(state, 2))
                assert.equals(2, diff.target_line(state, 3))
                assert.equals(6, diff.target_line(state, 5))

                diff.render(state, {
                    path = "a.txt",
                    language = "Text",
                    left = { "a", "x", "c" },
                    right = { "a", "c" },
                    aligned_lines = { { 0, 0 }, { 1, nil }, { 2, 1 } },
                    removed = { [1] = { { start = 0, ["end"] = 1 } } },
                    added = {},
                })

                assert.equals(1, diff.target_line(state, 2))
                vim.api.nvim_set_current_win(right_win)
                assert.equals(2, diff.target_line(state, 2))
            end)

            it("keeps the top change visible and balances the split after further resizing", function()
                local state = split_state()
                state.current_file_idx = 1
                vim.bo[left_buf].buftype = "nofile"
                local file = stacked_file()
                for i = 1, 40 do
                    table.insert(file.left, "tail")
                    table.insert(file.right, "tail")
                    table.insert(file.aligned_lines, { i + 4, i + 5 })
                end
                diff.render(state, file)
                vim.wo[right_win][0].scrolloff = 0
                vim.fn.winrestview({ lnum = 2, topline = 2 })

                diff.set_layout(state, "inline")
                vim.cmd("redraw!")
                assert.equals(2, vim.fn.line("w0"))
                assert.equals("x = 2", vim.api.nvim_get_current_line())
                assert.is_true(vim.fn.screenpos(right_win, 2, 1).row > 0)

                diff.set_layout(state, "split")
                vim.api.nvim_win_set_width(state.left_win, 15)
                diff.set_layout(state, "split")
                local left = vim.api.nvim_win_get_width(state.left_win)
                local right = vim.api.nvim_win_get_width(right_win)
                assert.is_true(math.abs(left - right) <= 1)
                assert.equals("x = 2", vim.api.nvim_get_current_line())
            end)

            it("keeps the cursor on the same old line when lines are inserted above", function()
                local state = inline_state()
                local old_file = contexts("a", "b", "c")
                local new_file = {
                    path = "a.txt",
                    language = "Text",
                    left = { "a", "b", "c" },
                    right = { "x", "y", "a", "b", "c" },
                    aligned_lines = { { nil, 0 }, { nil, 1 }, { 0, 2 }, { 1, 3 }, { 2, 4 } },
                    removed = {},
                    added = { [0] = { { start = 0, ["end"] = 1 } }, [1] = { { start = 0, ["end"] = 1 } } },
                }

                diff.render(state, old_file)
                vim.api.nvim_win_set_cursor(right_win, { 3, 0 })
                diff.refresh(state, old_file, new_file)

                assert.same({ "x", "y", "a", "b", "c" }, vim.api.nvim_buf_get_lines(right_buf, 0, -1, false))
                assert.same({ 5, 0 }, vim.api.nvim_win_get_cursor(right_win))
            end)

            it("clamps the cursor when its line no longer exists", function()
                local state = inline_state()
                local old_file = {
                    path = "a.txt",
                    language = "Text",
                    left = { "a", "b" },
                    right = { "a", "b", "c", "d" },
                    aligned_lines = { { 0, 0 }, { 1, 1 }, { nil, 2 }, { nil, 3 } },
                    removed = {},
                    added = { [2] = { { start = 0, ["end"] = 1 } }, [3] = { { start = 0, ["end"] = 1 } } },
                }

                diff.render(state, old_file)
                vim.api.nvim_win_set_cursor(right_win, { 4, 0 })
                diff.refresh(state, old_file, contexts("a", "b"))

                assert.same({ 2, 0 }, vim.api.nvim_win_get_cursor(right_win))
            end)

            it("highlights deleted virtual lines from the old text and real lines from the new text", function()
                require("majjit.difftastic.highlight").setup()
                diff.render(inline_state(), {
                    path = "a.lua",
                    language = "Lua",
                    left = { "-- top", "local s = [[", "y", "]]", "return s" },
                    right = { "-- top", "local s = 1", "return s" },
                    aligned_lines = { { 0, 0 }, { 1, 1 }, { 2, nil }, { 3, nil }, { 4, 2 } },
                    removed = {
                        [1] = { { start = 0, ["end"] = 12 } },
                        [2] = { { start = 0, ["end"] = 1 } },
                        [3] = { { start = 0, ["end"] = 2 } },
                    },
                    added = { [1] = { { start = 0, ["end"] = 11 } } },
                })

                assert.same(
                    { "-- top", "local s = 1", "return s" },
                    vim.api.nvim_buf_get_lines(right_buf, 0, -1, false)
                )
                local langs = {}
                for _, capture in ipairs(vim.treesitter.get_captures(right_buf, 1)) do
                    langs[capture.lang] = true
                end
                assert.same({ lua = true }, langs)

                local vlines
                for _, mark in
                    ipairs(vim.api.nvim_buf_get_extmarks(right_buf, -1, { 1, 0 }, { 1, 0 }, { details = true }))
                do
                    if mark[4].virt_lines then vlines = mark[4].virt_lines end
                end
                assert.equals(3, #vlines)
                assert.equals("y", vlines[2][1][1])
                assert.equals("]]", vlines[3][1][1])
            end)

            it("wraps deleted virtual lines when wrap is enabled and keeps them single-row when disabled", function()
                local width = vim.api.nvim_win_get_width(right_win)
                local long_old = string.rep("x", width + 5)
                diff.render(inline_state(), {
                    path = "a.txt",
                    language = "Text",
                    left = { "top", long_old, "", "bottom" },
                    right = { "top", "new", "bottom" },
                    aligned_lines = { { 0, 0 }, { 1, 1 }, { 2, nil }, { 3, 2 } },
                    removed = { [1] = { { start = 0, ["end"] = #long_old } } },
                    added = { [1] = { { start = 0, ["end"] = 3 } } },
                })

                vim.wo[right_win].wrap = true
                vim.cmd("redraw!")
                -- 2 wrapped rows for long_old + 1 row for the empty deleted line
                assert.equals(3, vim.api.nvim_win_text_height(right_win, { start_row = 1, end_row = 1 }).fill)

                vim.wo[right_win].wrap = false
                vim.cmd("redraw!")
                assert.equals(2, vim.api.nvim_win_text_height(right_win, { start_row = 1, end_row = 1 }).fill)
            end)
        end)
    end)

    describe("hunk navigation", function()
        it("moves between rendered hunks in the focused pane and stops at either end", function()
            local change = { { start = 0, ["end"] = 1 } }
            local file = {
                path = "a.txt",
                language = "Text",
                left = { "a", "b", "c", "d", "e", "f" },
                right = { "a", "B", "c", "d", "E", "f" },
                aligned_lines = { { 0, 0 }, { 1, 1 }, { 2, 2 }, { 3, 3 }, { 4, 4 }, { 5, 5 } },
                removed = { [1] = change, [4] = change },
                added = { [1] = change, [4] = change },
            }
            for _, case in ipairs({
                { state = split_state(), win = left_win, hunks = { "b", "e" } },
                { state = split_state(), win = right_win, hunks = { "B", "E" } },
                { state = inline_state(), win = right_win, hunks = { "B", "E" } },
            }) do
                local state = case.state
                diff.render(state, file)
                vim.api.nvim_set_current_win(case.win)
                local line = vim.api.nvim_get_current_line

                assert.is_false(diff.prev_hunk(state))
                assert.is_true(diff.next_hunk(state))
                assert.equals(case.hunks[1], line())
                assert.is_true(diff.next_hunk(state))
                assert.equals(case.hunks[2], line())
                assert.is_false(diff.next_hunk(state))
                assert.equals(case.hunks[2], line())
                assert.is_true(diff.prev_hunk(state))
                assert.equals(case.hunks[1], line())

                vim.cmd("normal! G")
                diff.first_hunk(state)
                assert.equals(case.hunks[1], line())
            end
        end)
    end)
end)
