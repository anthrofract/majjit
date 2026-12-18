--- Split and inline diff display.
local M = {}

local FILLER = string.rep("╱", 500)
local MAX_VIRT_SYNTAX_BYTES = 4096
local STATUSCOLUMN = "%=%{v:virtnum==0?v:lnum:''} %s"
local LEFT_NS = vim.api.nvim_create_namespace("difft-left")
local RIGHT_NS = vim.api.nvim_create_namespace("difft-right")

local syntax = require("majjit.difftastic.syntax")

local REMOVED =
    { line = "DifftRemovedLine", sign = { sign_text = "┃", sign_hl_group = "DiffRemoved", priority = 100 } }
local ADDED = { line = "DifftAddedLine", sign = { sign_text = "┃", sign_hl_group = "DiffAdded", priority = 100 } }

local function setup_diff_buffer(buf, hidden)
    vim.bo[buf].buftype = "nofile"
    vim.bo[buf].bufhidden = hidden or "wipe"
    vim.bo[buf].swapfile = false
    vim.bo[buf].modifiable = false
end

local function diff_wins(state)
    return state.left_win and { state.left_win, state.right_win } or { state.right_win }
end

local function balance_panes(state)
    local left = vim.api.nvim_win_get_width(state.left_win)
    local right = vim.api.nvim_win_get_width(state.right_win)
    if math.abs(left - right) > 1 then
        vim.api.nvim_win_set_width(state.left_win, math.floor((left + right) / 2))
    end
end

function M.apply_win_opts(state)
    local split = state.left_win ~= nil
    for _, win in ipairs(diff_wins(state)) do
        if vim.api.nvim_win_is_valid(win) then
            local opts = vim.wo[win][0]
            opts.wrap = not split and state.inline_wrap
            opts.scrollbind = split
            opts.cursorbind = false
            opts.number = true
            opts.signcolumn = "yes"
            opts.statuscolumn = STATUSCOLUMN
        end
    end
end

local function apply_layout(state, layout)
    local split = layout == "split"
    if split then
        state.left_win = vim.api.nvim_open_win(state.left_buf, false, { split = "left", win = state.right_win })
        balance_panes(state)
    elseif state.left_win then
        local left = state.left_win
        state.left_win = nil
        if vim.api.nvim_get_current_win() == left then vim.api.nvim_set_current_win(state.right_win) end
        vim.bo[state.left_buf].bufhidden = "hide"
        vim.api.nvim_win_close(left, false)
        vim.bo[state.left_buf].bufhidden = "wipe"
    end
    M.apply_win_opts(state)
end

function M.open(state, layout)
    state.hunk_positions = {}
    vim.cmd("wincmd l")
    state.right_win = vim.api.nvim_get_current_win()
    state.inline_wrap = vim.wo[state.right_win].wrap
    state.orig_statuscolumn = vim.wo[state.right_win].statuscolumn
    state.right_scratch_buf = state.right_buf
    state.right_is_real = false
    vim.bo[state.right_scratch_buf].buflisted = false
    state.left_buf = vim.api.nvim_create_buf(false, true)
    setup_diff_buffer(state.right_scratch_buf, "hide")
    setup_diff_buffer(state.left_buf, "wipe")
    apply_layout(state, layout)
end

function M.clear_marks(buf)
    if buf and vim.api.nvim_buf_is_valid(buf) then vim.api.nvim_buf_clear_namespace(buf, RIGHT_NS, 0, -1) end
end

-- Spans are sorted and disjoint. Only text in the gaps can be unchanged.
local function fully_changed(text, spans)
    if not spans then return false end
    local col = text:find("%S")
    if not col then return false end
    for _, span in ipairs(spans) do
        if col <= span.start then return false end
        if col <= span["end"] then
            col = text:find("%S", span["end"] + 1)
            if not col then return true end
        end
    end
    return false
end

local function buffer_marks(buf, ns)
    local limit = vim.api.nvim_buf_line_count(buf)
    return {
        range = function(line, start_col, end_col, group, priority)
            if line < 0 or line >= limit then return end
            local len = #(vim.api.nvim_buf_get_lines(buf, line, line + 1, false)[1] or "")
            start_col, end_col = math.min(start_col, len), math.min(end_col, len)
            if start_col < end_col then
                vim.api.nvim_buf_set_extmark(buf, ns, line, start_col, {
                    end_col = end_col,
                    hl_group = group,
                    priority = priority,
                })
            end
        end,
        line = function(line, mark)
            if not mark or line < 0 or line >= limit then return end
            vim.api.nvim_buf_set_extmark(buf, ns, line, 0, mark.sign)
            vim.api.nvim_buf_set_extmark(buf, ns, line, 0, {
                end_row = line + 1,
                end_col = 0,
                hl_eol = true,
                hl_group = mark.line,
                priority = 150,
            })
        end,
    }
end

local function tokenize(content)
    local tokens = vim.fn.matchstrlist({ content }, [[\w\+\|\s\+\|.]])
    local text = vim.tbl_map(function(token) return token.text end, tokens)
    return tokens, table.concat(text, "\n") .. "\n"
end

local function token_span(tokens, first, count)
    local last = tokens[first + count - 1]
    return { start = tokens[first].byteidx, ["end"] = last.byteidx + #last.text }
end

local function word_highlights(old_text, new_text)
    local left_tokens, a = tokenize(old_text)
    local right_tokens, b = tokenize(new_text)
    local removed, added = {}, {}
    for _, h in ipairs(vim.text.diff(a, b, { algorithm = "patience", result_type = "indices" })) do
        if h[2] > 0 then removed[#removed + 1] = token_span(left_tokens, h[1], h[2]) end
        if h[4] > 0 then added[#added + 1] = token_span(right_tokens, h[3], h[4]) end
    end
    if #removed == 0 or fully_changed(old_text, removed) then removed = nil end
    if #added == 0 or fully_changed(new_text, added) then added = nil end
    return removed, added
end

-- Join changed words across whitespace without modifying the source spans
local function join_spans(text, spans)
    if not spans or #spans == 0 then return nil end
    local joined = {}
    local start_col, end_col = spans[1].start, spans[1]["end"]
    for i = 2, #spans do
        local hl = spans[i]
        local non_space = text:find("%S", end_col + 1)
        if non_space and non_space <= hl.start then
            if start_col < end_col then joined[#joined + 1] = { start = start_col, ["end"] = end_col } end
            start_col = hl.start
        end
        end_col = hl["end"]
    end
    if start_col < end_col then joined[#joined + 1] = { start = start_col, ["end"] = end_col } end
    return #joined > 0 and joined or nil
end

local function set_lines(buf, ns, lines)
    vim.api.nvim_buf_clear_namespace(buf, ns, 0, -1)
    vim.bo[buf].modifiable = true
    vim.api.nvim_buf_set_lines(buf, 0, -1, false, lines)
    vim.bo[buf].modifiable = false
end

local function is_context(file, pair)
    local old, new = pair[1], pair[2]
    return old ~= nil and new ~= nil and not file.removed[old] and not file.added[new]
end

local function resolve_spans(file, pair)
    local old_ln, new_ln = pair[1], pair[2]
    local old_spans, new_spans = file.removed[old_ln], file.added[new_ln]
    local old_text = old_ln and file.left[old_ln + 1]
    local new_text = new_ln and file.right[new_ln + 1]
    local old_full, new_full = fully_changed(old_text, old_spans), fully_changed(new_text, new_spans)
    if old_full and new_full then
        old_spans, new_spans = word_highlights(old_text, new_text)
    elseif old_full then
        old_spans = nil
    elseif new_full then
        new_spans = nil
    end
    return old_spans, new_spans
end

local function highlight_side(marks, line, text, spans, range_hl, line_mark)
    marks.line(line, line_mark)
    local joined = join_spans(text, spans)
    if not joined then return end
    for _, span in ipairs(joined) do
        marks.range(line, span.start, span["end"], range_hl, 200)
    end
end

local function place_fillers(buf, ns, row, count, above)
    if count <= 0 then return end
    row = math.max(0, math.min(row, vim.api.nvim_buf_line_count(buf) - 1))
    local virt_lines = {}
    for i = 1, count do
        virt_lines[i] = { { FILLER, "DifftFiller" } }
    end
    vim.api.nvim_buf_set_extmark(buf, ns, row, 0, { virt_lines = virt_lines, virt_lines_above = above })
end

local function place_empty_side_fillers(buf, ns, count)
    if count <= 0 then return end
    vim.api.nvim_buf_set_extmark(buf, ns, 0, 0, {
        virt_text = { { FILLER, "DifftFiller" } },
        virt_text_pos = "overlay",
    })
    place_fillers(buf, ns, 0, count - 1, false)
end

local function build_deleted_virt_line(text, spans, syn_spans, use_treesitter)
    local base_hl = "DifftRemovedLine"
    if #text == 0 then return { { "", base_hl } } end
    if #text > MAX_VIRT_SYNTAX_BYTES then return { { text, base_hl }, { "", base_hl } } end

    local syn_at, syn_prio, chg_at = {}, {}, {}
    if use_treesitter and syn_spans then
        for _, sp in ipairs(syn_spans) do
            for col = sp.start_col + 1, math.min(sp.end_col, #text) do
                if not syn_prio[col] or sp.priority >= syn_prio[col] then
                    syn_prio[col], syn_at[col] = sp.priority, sp.hl_group
                end
            end
        end
    end
    for _, sp in ipairs(join_spans(text, spans) or {}) do
        for col = sp.start + 1, math.min(sp["end"], #text) do
            chg_at[col] = true
        end
    end

    local function spec(col)
        if use_treesitter then
            local bg = chg_at[col] and "DifftRemoved" or base_hl
            local syn = syn_at[col]
            if syn then return bg .. "\0" .. syn, { bg, syn } end
            return bg, bg
        end
        if chg_at[col] then return "fg", { base_hl, "DifftRemovedFg" } end
        return base_hl, base_hl
    end

    local chunks = {}
    local start = 1
    local prev_key, prev_hl = spec(1)
    for col = 2, #text do
        local key, hl = spec(col)
        if key ~= prev_key then
            chunks[#chunks + 1] = { text:sub(start, col - 1), prev_hl }
            start, prev_key, prev_hl = col, key, hl
        end
    end
    chunks[#chunks + 1] = { text:sub(start), prev_hl }
    chunks[#chunks + 1] = { "", base_hl }
    return chunks
end

-- Walk aligned_lines, grouping contiguous non-context rows into hunks
local function walk_hunks(file, left_count, right_count, on_context, on_hunk)
    local aligned, hunks = file.aligned_lines, {}
    local last_old, last_new, i = -1, -1, 1
    while i <= #aligned do
        local pair = aligned[i]
        if is_context(file, pair) then
            if on_context then on_context(pair[1], pair[2]) end
            last_old, last_new = pair[1], pair[2]
            i = i + 1
        else
            local start, prev_old, prev_new = i, last_old, last_new
            local first_old, first_new
            repeat
                local p = aligned[i]
                if p[1] then
                    first_old = first_old or p[1]
                    last_old = p[1]
                end
                if p[2] then
                    first_new = first_new or p[2]
                    last_new = p[2]
                end
                i = i + 1
            until i > #aligned or is_context(file, aligned[i])

            hunks[#hunks + 1] = {
                left = first_old and (first_old + 1) or math.min(math.max(prev_old + 2, 1), left_count),
                right = first_new and (first_new + 1) or math.min(math.max(prev_new + 2, 1), right_count),
            }
            on_hunk(start, i - 1, first_new, prev_new)
        end
    end
    return hunks, last_old, last_new
end

-- Emit removals before additions within each change block (for public diff.hunks)
local function inline_rows(file, first, last, append)
    local aligned, i = file.aligned_lines, first
    while i <= last do
        if is_context(file, aligned[i]) then
            local pair = aligned[i]
            append(pair[1], pair[2])
            i = i + 1
        else
            local start = i
            repeat
                if aligned[i][1] then append(aligned[i][1], nil) end
                i = i + 1
            until i > last or is_context(file, aligned[i])
            for j = start, i - 1 do
                if aligned[j][2] then append(nil, aligned[j][2]) end
            end
        end
    end
end

local embedded_marks = {
    line = function(row, mark) row.line_hl = mark.line end,
    range = function(row, start_col, end_col, group, priority)
        row.highlights[#row.highlights + 1] = {
            start_col = start_col,
            end_col = end_col,
            hl_group = group,
            priority = priority,
        }
    end,
}

local CONTEXT = 3

function M.hunks(file, highlight_mode)
    local hunks, old, new = {}, {}, {}
    local function append(lhs, rhs)
        local row = { old_line = lhs and lhs + 1, new_line = rhs and rhs + 1, highlights = {} }
        if rhs then
            row.text = file.right[row.new_line]
            new[rhs] = row
        else
            row.text = file.left[row.old_line]
            old[lhs] = row
        end
        local hunk = hunks[#hunks]
        hunk[#hunk + 1] = row
    end

    local first, last
    local function flush()
        if not first then return end
        hunks[#hunks + 1] = {}
        inline_rows(file, first, last, append)
    end
    for i, pair in ipairs(file.aligned_lines) do
        if not is_context(file, pair) then
            local start = math.max(1, i - CONTEXT)
            if not last or start > last + 1 then
                flush()
                first = start
            end
            last = math.min(#file.aligned_lines, i + CONTEXT)
        end
    end
    flush()
    if #hunks > 0 then
        local use_treesitter = highlight_mode ~= "difftastic"
        local lang = use_treesitter and syntax.language(file)
        if lang then syntax.highlight(lang, file, old, new, embedded_marks.range) end
        local removed_hl = use_treesitter and "DifftRemoved" or "DifftRemovedFg"
        local added_hl = use_treesitter and "DifftAdded" or "DifftAddedFg"
        for _, pair in ipairs(file.aligned_lines) do
            if not is_context(file, pair) then
                local old_ln, new_ln = pair[1], pair[2]
                local old_spans, new_spans = resolve_spans(file, pair)
                if old_ln and old[old_ln] then
                    highlight_side(embedded_marks, old[old_ln], file.left[old_ln + 1], old_spans, removed_hl, REMOVED)
                end
                if new_ln and new[new_ln] then
                    highlight_side(embedded_marks, new[new_ln], file.right[new_ln + 1], new_spans, added_hl, ADDED)
                end
            end
        end
    end
    return { hunks = hunks, message = file.message }
end

local function name_buffer(buf, side, path)
    local name = path and ("difftastic://" .. side .. "/" .. path) or ""
    if vim.api.nvim_buf_get_name(buf) ~= name then vim.api.nvim_buf_set_name(buf, name) end
end

local function sync_treesitter(state, key, buf, lang)
    if state[key] and state[key] ~= lang then
        pcall(vim.treesitter.stop, buf)
        state[key] = nil
    end
    if lang and state[key] ~= lang and pcall(vim.treesitter.start, buf, lang) then state[key] = lang end
end

local function clamp_cursor(buf, lnum, col)
    local row = math.max(1, math.min(lnum, vim.api.nvim_buf_line_count(buf)))
    local len = #(vim.api.nvim_buf_get_lines(buf, row - 1, row, false)[1] or "")
    return { row, math.max(0, math.min(col or 0, len)) }
end

local function visual_row(aligned, side, topline, topfill)
    local target = topline - 1
    for i, pair in ipairs(aligned) do
        if pair[side] == target then return math.max(1, i - (topfill or 0)) end
    end
    return math.min(math.max(topline, 1), math.max(#aligned, 1))
end

local function aligned_view(aligned, row, side, line_count)
    local pair = aligned[row]
    if not pair then return math.max(line_count, 1), 0 end
    if pair[side] then return pair[side] + 1, 0 end
    for k = row + 1, #aligned do
        if aligned[k][side] then return aligned[k][side] + 1, k - row end
    end
    return math.max(line_count, 1), 0
end

local function map_line(aligned, from_side, lnum, to_count)
    local to_side, target, idx = 3 - from_side, lnum - 1, nil
    for i, pair in ipairs(aligned) do
        if pair[from_side] == target then
            idx = i
            break
        end
    end
    if not idx then return math.min(lnum, math.max(to_count, 1)) end
    for distance = 0, #aligned do
        local above, below = aligned[idx - distance], aligned[idx + distance]
        local found = (above and above[to_side]) or (below and below[to_side])
        if found then return found + 1 end
    end
    return math.min(1, math.max(to_count, 1))
end

local function sync_split_view(state, file, vis_top, left_lnum, left_col, right_lnum, right_col, keep_right)
    if not state.left_win or not vim.api.nvim_win_is_valid(state.left_win) then return end
    local aligned = file.aligned_lines
    local left_top, left_fill = aligned_view(aligned, vis_top, 1, vim.api.nvim_buf_line_count(state.left_buf))
    local lc = clamp_cursor(state.left_buf, left_lnum, left_col)

    vim.wo[state.left_win][0].scrollbind = false
    vim.wo[state.right_win][0].scrollbind = false
    vim.api.nvim_win_call(
        state.left_win,
        function() vim.fn.winrestview({ lnum = lc[1], col = lc[2], topline = left_top, topfill = left_fill }) end
    )
    if not keep_right then
        local right_top, right_fill = aligned_view(aligned, vis_top, 2, vim.api.nvim_buf_line_count(state.right_buf))
        local rc = clamp_cursor(state.right_buf, right_lnum, right_col)
        vim.api.nvim_win_call(
            state.right_win,
            function() vim.fn.winrestview({ lnum = rc[1], col = rc[2], topline = right_top, topfill = right_fill }) end
        )
    end
    vim.wo[state.left_win][0].scrollbind = true
    vim.wo[state.right_win][0].scrollbind = true
end

local function render_split(state, file, use_treesitter, lang)
    local left_buf, right_buf = state.left_buf, state.right_buf
    set_lines(left_buf, LEFT_NS, #file.left > 0 and file.left or { "" })
    sync_treesitter(state, "left_syntax_lang", left_buf, lang)

    if state.right_is_real then
        vim.api.nvim_buf_clear_namespace(right_buf, RIGHT_NS, 0, -1)
    else
        set_lines(right_buf, RIGHT_NS, #file.right > 0 and file.right or { "" })
        sync_treesitter(state, "right_syntax_lang", right_buf, lang)
    end

    local left_marks, right_marks = buffer_marks(left_buf, LEFT_NS), buffer_marks(right_buf, RIGHT_NS)
    local removed_hl = use_treesitter and "DifftRemoved" or "DifftRemovedFg"
    local added_hl = use_treesitter and "DifftAdded" or "DifftAddedFg"
    local fill = { 0, 0 }
    local function flush(side, buf, ns, row)
        if fill[side] > 0 then
            place_fillers(buf, ns, row, fill[side], true)
            fill[side] = 0
        end
    end

    local hunks, last_old, last_new = walk_hunks(
        file,
        vim.api.nvim_buf_line_count(left_buf),
        vim.api.nvim_buf_line_count(right_buf),
        function(old_ln, new_ln)
            flush(1, left_buf, LEFT_NS, old_ln)
            flush(2, right_buf, RIGHT_NS, new_ln)
        end,
        function(start, finish)
            for idx = start, finish do
                local pair = file.aligned_lines[idx]
                local old_ln, new_ln = pair[1], pair[2]
                local old_spans, new_spans = resolve_spans(file, pair)
                if old_ln then
                    flush(1, left_buf, LEFT_NS, old_ln)
                    highlight_side(left_marks, old_ln, file.left[old_ln + 1], old_spans, removed_hl, REMOVED)
                else
                    fill[1] = fill[1] + 1
                end
                if new_ln then
                    flush(2, right_buf, RIGHT_NS, new_ln)
                    highlight_side(right_marks, new_ln, file.right[new_ln + 1], new_spans, added_hl, ADDED)
                else
                    fill[2] = fill[2] + 1
                end
            end
        end
    )
    state.hunk_positions = hunks

    if #file.left == 0 and #file.right > 0 then
        place_empty_side_fillers(left_buf, LEFT_NS, #file.right)
    elseif fill[1] > 0 then
        place_fillers(left_buf, LEFT_NS, math.max(last_old, 0), fill[1], false)
    end

    if #file.right == 0 and #file.left > 0 then
        if state.right_is_real then
            place_fillers(right_buf, RIGHT_NS, 0, #file.left, true)
        else
            place_empty_side_fillers(right_buf, RIGHT_NS, #file.left)
        end
    elseif fill[2] > 0 then
        place_fillers(right_buf, RIGHT_NS, math.max(last_new, 0), fill[2], false)
    end
end

local function render_inline(state, file, use_treesitter, lang)
    local right_buf = state.right_buf
    local removed_hl = use_treesitter and "DifftRemoved" or "DifftRemovedFg"
    local added_hl = use_treesitter and "DifftAdded" or "DifftAddedFg"

    -- Deleted file in scratch buffer: show removed lines directly so the whole file is scrollable
    if not state.right_is_real and #file.right == 0 and #file.left > 0 then
        state.inline_deleted_only = true
        set_lines(right_buf, RIGHT_NS, file.left)
        sync_treesitter(state, "right_syntax_lang", right_buf, lang)
        local marks = buffer_marks(right_buf, RIGHT_NS)
        for _, pair in ipairs(file.aligned_lines) do
            if pair[1] then
                highlight_side(marks, pair[1], file.left[pair[1] + 1], resolve_spans(file, pair), removed_hl, REMOVED)
            end
        end
        state.hunk_positions = { { left = 1, right = 1 } }
        return
    end

    if state.right_is_real then
        vim.api.nvim_buf_clear_namespace(right_buf, RIGHT_NS, 0, -1)
    else
        set_lines(right_buf, RIGHT_NS, #file.right > 0 and file.right or { "" })
        sync_treesitter(state, "right_syntax_lang", right_buf, lang)
    end

    local right_marks = buffer_marks(right_buf, RIGHT_NS)
    local right_count = vim.api.nvim_buf_line_count(right_buf)
    local deleted_blocks, removed_target = {}, {}

    state.hunk_positions = walk_hunks(
        file,
        math.max(#file.left, 1),
        right_count,
        nil,
        function(start, finish, first_new, prev_new)
            local removed_rows = {}
            for idx = start, finish do
                local pair = file.aligned_lines[idx]
                local old_ln, new_ln = pair[1], pair[2]
                local old_spans, new_spans = resolve_spans(file, pair)
                if old_ln then
                    removed_rows[#removed_rows + 1] = { line = old_ln, spans = old_spans }
                    removed_target[old_ln] = old_ln
                end
                if new_ln then
                    highlight_side(right_marks, new_ln, file.right[new_ln + 1], new_spans, added_hl, ADDED)
                end
            end
            if #removed_rows > 0 then
                local anchor, above
                if first_new then
                    anchor, above = first_new, true
                elseif prev_new + 1 < right_count then
                    anchor, above = prev_new + 1, true
                else
                    anchor, above = math.max(right_count - 1, 0), false
                end
                deleted_blocks[#deleted_blocks + 1] = { anchor = anchor, above = above, rows = removed_rows }
            end
        end
    )

    if #deleted_blocks == 0 then return end

    local syn_by_line = {}
    if use_treesitter and lang then
        syntax.project(lang, file.left, removed_target, function(line, start_col, end_col, hl_group, priority)
            local list = syn_by_line[line] or {}
            syn_by_line[line] = list
            list[#list + 1] = { start_col = start_col, end_col = end_col, hl_group = hl_group, priority = priority }
        end)
    end

    for _, block in ipairs(deleted_blocks) do
        local virt_lines = {}
        for j, item in ipairs(block.rows) do
            virt_lines[j] = build_deleted_virt_line(
                file.left[item.line + 1] or "",
                item.spans,
                syn_by_line[item.line],
                use_treesitter
            )
        end
        vim.api.nvim_buf_set_extmark(right_buf, RIGHT_NS, block.anchor, 0, {
            virt_lines = virt_lines,
            virt_lines_above = block.above,
            virt_lines_overflow = "auto",
        })
    end
end

function M.render(state, file, message, preserve_view)
    local entry = file or (state.current_file_idx and state.files[state.current_file_idx])
    if state.left_buf then name_buffer(state.left_buf, "old", entry and (entry.moved_from or entry.path)) end
    if not state.right_is_real then name_buffer(state.right_buf, "new", entry and entry.path) end

    state.displayed, state.message = file, message
    state.hunk_positions, state.inline_deleted_only = {}, false

    local inline = not state.left_win
    local has_lines = file and #file.aligned_lines > 0
    local use_treesitter = state.config.highlight_mode ~= "difftastic"
    local lang = has_lines and use_treesitter and syntax.language(file)

    if not has_lines then
        sync_treesitter(state, "left_syntax_lang", state.left_buf, nil)
        if state.right_is_real then
            vim.api.nvim_buf_clear_namespace(state.right_buf, RIGHT_NS, 0, -1)
            if not inline then set_lines(state.left_buf, LEFT_NS, { "" }) end
            return
        end
        sync_treesitter(state, "right_syntax_lang", state.right_buf, nil)
        local lines = { message or (file and (file.message or "-- Empty --")) or "No changes" }
        if not inline then set_lines(state.left_buf, LEFT_NS, lines) end
        set_lines(state.right_buf, RIGHT_NS, lines)
        return
    end

    if inline then
        sync_treesitter(state, "left_syntax_lang", state.left_buf, nil)
        render_inline(state, file, use_treesitter, lang)
    else
        render_split(state, file, use_treesitter, lang)
    end

    if preserve_view then return end

    if inline then
        vim.api.nvim_win_set_cursor(state.right_win, { 1, 0 })
    else
        sync_split_view(state, file, 1, 1, 0, 1, 0)
    end
end

function M.target_line(state, row)
    if state.inline_deleted_only then return 1 end
    if state.left_win and vim.api.nvim_get_current_win() == state.left_win and state.displayed then
        return map_line(state.displayed.aligned_lines, 1, row, math.max(#state.displayed.right, 1))
    end
    return math.max(1, row)
end

local function get_diff_win(state)
    local win = vim.api.nvim_get_current_win() == state.left_win and state.left_win or state.right_win
    if win and vim.api.nvim_win_is_valid(win) then return win end
end

function M.goto_line(state, line, side)
    local file = state.displayed
    if not file or #file.aligned_lines == 0 then return false end
    local old_side = side == "old"
    if old_side and line > #file.left or not old_side and line > #file.right then return false end

    local current = vim.api.nvim_get_current_win()
    if state.left_win then
        local left_lnum = old_side and line or map_line(file.aligned_lines, 2, line, #file.left)
        local right_lnum = old_side and map_line(file.aligned_lines, 1, line, #file.right) or line
        local vis = visual_row(file.aligned_lines, old_side and 1 or 2, line, 0)
        if current == state.left_win or current == state.right_win then
            vim.api.nvim_set_current_win(old_side and state.left_win or state.right_win)
        end
        sync_split_view(state, file, vis, left_lnum, 0, right_lnum, 0)
        return true
    end

    local target = old_side
            and (state.inline_deleted_only and line or map_line(file.aligned_lines, 1, line, #file.right))
        or line
    vim.api.nvim_win_set_cursor(state.right_win, clamp_cursor(state.right_buf, target, 0))
    return true
end

function M.refresh(state, old_file, new_file)
    local focused = vim.api.nvim_get_current_win()
    local right_view = vim.api.nvim_win_call(state.right_win, vim.fn.winsaveview)
    local left_view = state.left_win and vim.api.nvim_win_call(state.left_win, vim.fn.winsaveview)

    M.render(state, new_file, nil, true)

    local aligned = new_file.aligned_lines
    if state.left_win and #aligned > 0 then
        local follow_right = state.right_is_real or (old_file and old_file.preview and focused == state.right_win)
        local left_count = vim.api.nvim_buf_line_count(state.left_buf)
        local right_count = vim.api.nvim_buf_line_count(state.right_buf)
        local left_lnum, right_lnum, vis_top
        if follow_right then
            right_lnum = math.min(right_view.lnum, right_count)
            left_lnum = map_line(aligned, 2, right_lnum, left_count)
            vis_top = visual_row(aligned, 2, right_view.topline, right_view.topfill)
        else
            left_lnum = math.min(left_view.lnum, left_count)
            right_lnum = map_line(aligned, 1, left_lnum, right_count)
            vis_top = visual_row(aligned, 1, left_view.topline, left_view.topfill)
        end
        sync_split_view(
            state,
            new_file,
            vis_top,
            left_lnum,
            left_view.col,
            right_lnum,
            right_view.col,
            state.right_is_real
        )
    elseif not state.left_win and not state.right_is_real then
        local right_count = vim.api.nvim_buf_line_count(state.right_buf)
        local lnum = right_view.lnum
        if old_file and not old_file.preview and #old_file.aligned_lines > 0 and #aligned > 0 then
            local old_lnum = map_line(old_file.aligned_lines, 2, right_view.lnum, math.max(#old_file.left, 1))
            lnum = map_line(aligned, 1, old_lnum, right_count)
        end
        local rc = clamp_cursor(state.right_buf, lnum, right_view.col)
        right_view.topline = math.max(rc[1] - (right_view.lnum - right_view.topline), 1)
        right_view.lnum, right_view.col = rc[1], rc[2]
        vim.api.nvim_win_call(state.right_win, function() vim.fn.winrestview(right_view) end)
    end

    if vim.api.nvim_win_is_valid(focused) and vim.api.nvim_get_current_win() ~= focused then
        vim.api.nvim_set_current_win(focused)
    end
end

function M.set_layout(state, layout)
    if layout == "split" and state.left_win then return balance_panes(state) end
    if layout == "inline" and not state.left_win then return end

    local win = get_diff_win(state)
    local from_left = win == state.left_win
    local view = vim.api.nvim_win_call(win, vim.fn.winsaveview)
    view.leftcol, view.skipcol = 0, 0
    if not state.left_win then state.inline_wrap = vim.wo[state.right_win].wrap end

    apply_layout(state, layout)
    if not state.current_file_idx and not state.operation then return end

    local file = state.displayed
    M.render(state, file, state.message, true)
    if not file or #file.aligned_lines == 0 then return end

    local aligned = file.aligned_lines
    local right_count = vim.api.nvim_buf_line_count(state.right_buf)
    if state.left_win then
        local right_lnum = math.min(view.lnum, right_count)
        local left_lnum = map_line(aligned, 2, right_lnum, vim.api.nvim_buf_line_count(state.left_buf))
        sync_split_view(state, file, visual_row(aligned, 2, view.topline, 0), left_lnum, 0, right_lnum, view.col)
    else
        local target = from_left and map_line(aligned, 1, view.lnum, right_count) or view.lnum
        local rc = clamp_cursor(state.right_buf, target, view.col)
        local top = from_left and map_line(aligned, 1, view.topline, right_count) or view.topline
        view.lnum, view.col, view.topline = rc[1], rc[2], math.max(1, math.min(top, right_count))
        vim.api.nvim_win_call(state.right_win, function() vim.fn.winrestview(view) end)
    end
end

local function hunk_line(state, win, hunk)
    if state.left_win and win == state.left_win then return hunk.left end
    return state.inline_deleted_only and hunk.left or hunk.right
end

function M.next_hunk(state)
    local win = #state.hunk_positions > 0 and get_diff_win(state)
    if not win then return false end
    local line = vim.api.nvim_win_get_cursor(win)[1]
    for _, hunk in ipairs(state.hunk_positions) do
        local pos = hunk_line(state, win, hunk)
        if pos > line then
            vim.api.nvim_win_set_cursor(win, { pos, 0 })
            return true
        end
    end
    return false
end

function M.prev_hunk(state)
    local win = #state.hunk_positions > 0 and get_diff_win(state)
    if not win then return false end
    local line = vim.api.nvim_win_get_cursor(win)[1]
    for i = #state.hunk_positions, 1, -1 do
        local pos = hunk_line(state, win, state.hunk_positions[i])
        if pos < line then
            vim.api.nvim_win_set_cursor(win, { pos, 0 })
            return true
        end
    end
    return false
end

function M.first_hunk(state)
    local win = #state.hunk_positions > 0 and get_diff_win(state)
    if win then vim.api.nvim_win_set_cursor(win, { hunk_line(state, win, state.hunk_positions[1]), 0 }) end
end

return M
