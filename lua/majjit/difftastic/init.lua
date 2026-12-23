--- Difftastic diff viewer for Neovim.
local M = {}

local Loader = require("majjit.difftastic.loader")
local diff = require("majjit.difftastic.diff")
local tree = require("majjit.difftastic.tree")
local highlight = require("majjit.difftastic.highlight")
local keymaps = require("majjit.difftastic.keymaps")

local LIVE_DEBOUNCE_MS = 100
local IGNORE = vim.api.nvim_replace_termcodes("<Ignore>", true, false, true)

--- Default configuration
local defaults = {
    --- Highlight mode: "treesitter" (default) or "difftastic" (no syntax, colored changes only)
    highlight_mode = "treesitter",
    --- When true, scroll to first hunk after opening a file
    scroll_to_first_hunk = true,
    keymaps = {
        next_file = "]f",
        prev_file = "[f",
        next_hunk = "]c",
        prev_hunk = "[c",
        close = "q",
        select = "<CR>",
        goto_file = "gf",
        toggle_layout = "<localleader>i",
    },
    tree = {
        width = 40,
        icons = {
            enable = true,
            dir_open = "",
            dir_closed = "",
        },
    },
}

M.state = { files = {} }

--- Initialize the plugin with user options.
--- @param opts table|nil User configuration
function M.setup(opts)
    M.config = vim.tbl_deep_extend("force", defaults, opts or {})
    highlight.setup(M.config.highlights)
end

local function cancel_live(state)
    local live = state.live
    if not live then return end
    state.live = nil
    if live.timer and not live.timer:is_closing() then
        live.timer:stop()
        live.timer:close()
    end
    if live.cancel then live.cancel() end
end

local function dispose(state)
    cancel_live(state)
    keymaps.detach(state)
    if state.right_is_real then diff.clear_marks(state.right_buf) end
    if state.group then pcall(vim.api.nvim_del_augroup_by_id, state.group) end
    if state.stop_watch then state.stop_watch() end
    state.loader:close()
    M.state = { files = {} }
end

local function close_window(win, state, keep_real)
    if not win or not vim.api.nvim_win_is_valid(win) then return end
    if #vim.api.nvim_list_tabpages() == 1 and vim.fn.winnr("$") == 1 then
        if keep_real then
            vim.wo[win][0].scrollbind = false
            vim.wo[win][0].statuscolumn = state.orig_statuscolumn or ""
            vim.wo[win][0].wrap = state.inline_wrap
        else
            vim.api.nvim_win_set_buf(win, vim.api.nvim_create_buf(true, false))
        end
    else
        vim.api.nvim_win_close(win, false)
    end
end

-- Leave any windows the user has repurposed alone, and never delete real file buffers
local function close_panes(state)
    for _, buf in pairs({ state.tree_buf, state.left_buf, state.right_scratch_buf }) do
        if vim.api.nvim_buf_is_valid(buf) then
            for _, win in ipairs(vim.fn.win_findbuf(buf)) do
                close_window(win, state, false)
            end
            if vim.api.nvim_buf_is_valid(buf) then vim.api.nvim_buf_delete(buf, { force = true }) end
        end
    end
    if
        state.right_is_real
        and state.right_win
        and vim.api.nvim_win_is_valid(state.right_win)
        and vim.api.nvim_win_get_buf(state.right_win) == state.right_buf
    then
        close_window(state.right_win, state, true)
    end
end

local function lines_equal(buf_lines, file_lines)
    if #file_lines == 0 then return #buf_lines == 1 and buf_lines[1] == "" end
    if #buf_lines ~= #file_lines then return false end
    for i = 1, #buf_lines do
        if buf_lines[i] ~= file_lines[i] then return false end
    end
    return true
end

local function buffer_text(buf_lines)
    if #buf_lines == 1 and buf_lines[1] == "" then return "" end
    return table.concat(buf_lines, "\n") .. "\n"
end

local function is_real_file(state, entry, file)
    return state.working_copy
        and entry
        and entry.status ~= "deleted"
        and not entry.symlink
        and not (file and file.message)
end

local function open_real_buf(state, abs_path)
    local stat = vim.uv.fs_stat(abs_path)
    if not stat or stat.type ~= "file" then return nil end

    local existing = vim.fn.bufadd(abs_path)
    if vim.api.nvim_buf_is_loaded(existing) then
        if not vim.bo[existing].modified then
            vim.api.nvim_buf_call(existing, function() vim.cmd("silent! checktime " .. existing) end)
        end
        if vim.api.nvim_win_get_buf(state.right_win) ~= existing then
            vim.api.nvim_win_set_buf(state.right_win, existing)
        end
        return existing
    end

    -- Park the scratch buffer so :edit never raises E37 when leaving a modified buffer
    if vim.api.nvim_win_get_buf(state.right_win) ~= state.right_scratch_buf then
        vim.api.nvim_win_set_buf(state.right_win, state.right_scratch_buf)
    end
    local ok = pcall(
        vim.api.nvim_win_call,
        state.right_win,
        function()
            vim.cmd.edit({ args = { abs_path }, magic = { file = false } })
        end
    )
    local buf = ok and vim.api.nvim_win_get_buf(state.right_win) or nil
    return buf ~= state.right_scratch_buf and buf or nil
end

local function show_diff(state, file)
    if state.displayed then
        if file ~= state.displayed then diff.refresh(state, state.displayed, file) end
        return
    end
    diff.render(state, file)
    local jump = state.pending_jump
    state.pending_jump = nil
    if jump and jump.line and diff.goto_line(state, jump.line, jump.side) then return end
    if state.config.scroll_to_first_hunk then diff.first_hunk(state) end
end

local function live_matches(state, buf, entry, tick)
    local r = state.rendered_live
    return r and r.buf == buf and r.tick == tick and r.old_id == entry.old_id and not r.preview
end

local function set_right_buffer(state, abs_path)
    if not state.right_win or not vim.api.nvim_win_is_valid(state.right_win) then return false end
    local current = vim.api.nvim_win_get_buf(state.right_win)

    if not abs_path then
        if not state.right_is_real and current == state.right_scratch_buf then return false end
    elseif state.right_is_real and current == state.right_buf and vim.api.nvim_buf_is_valid(state.right_buf) then
        local name = vim.api.nvim_buf_get_name(state.right_buf)
        if name ~= "" and vim.fs.normalize(name) == vim.fs.normalize(abs_path) then
            if not vim.bo[state.right_buf].modified then
                vim.api.nvim_buf_call(state.right_buf, function() vim.cmd("silent! checktime " .. state.right_buf) end)
            end
            return true
        end
    end

    if state.right_is_real then
        cancel_live(state)
        diff.clear_marks(state.right_buf)
        keymaps.detach(state)
        state.rendered_live = nil
    end

    state.switching = true
    local ok, buf = pcall(function() return abs_path and open_real_buf(state, abs_path) or nil end)
    if ok and buf then
        state.right_buf, state.right_is_real = buf, true
    else
        if vim.api.nvim_win_get_buf(state.right_win) ~= state.right_scratch_buf then
            vim.api.nvim_win_set_buf(state.right_win, state.right_scratch_buf)
        end
        state.right_buf, state.right_is_real = state.right_scratch_buf, false
    end
    state.switching = false

    diff.apply_win_opts(state)
    if state.right_is_real and vim.api.nvim_get_current_tabpage() == state.diff_tabpage then
        keymaps.attach(state, state.right_buf, M)
    end
    return state.right_is_real
end

local function is_active_real(state, entry, buf)
    return state == M.state
        and state.right_is_real
        and state.right_buf == buf
        and vim.api.nvim_buf_is_valid(buf)
        and state.files[state.current_file_idx] == entry
        and vim.api.nvim_get_current_tabpage() == state.diff_tabpage
end

local function run_live_diff(state, entry, buf)
    if not is_active_real(state, entry, buf) then return end
    local tick = vim.api.nvim_buf_get_changedtick(buf)
    if live_matches(state, buf, entry, tick) then return end

    local live = {}
    state.live = live
    live.cancel = entry.diff_live(buffer_text(vim.api.nvim_buf_get_lines(buf, 0, -1, false)), function(new_file, err)
        if state.live == live then state.live = nil end
        if not is_active_real(state, entry, buf) or vim.api.nvim_buf_get_changedtick(buf) ~= tick then return end
        if err then return vim.notify(tostring(err), vim.log.levels.ERROR) end
        state.rendered_live = { buf = buf, tick = tick, old_id = entry.old_id }
        show_diff(state, new_file)
    end)
end

local function schedule_live_diff(state, entry, buf, delay_ms)
    cancel_live(state)
    if not entry or not entry.diff_live then return end
    if delay_ms <= 0 then return run_live_diff(state, entry, buf) end

    local timer = assert(vim.uv.new_timer())
    local live = { timer = timer }
    state.live = live
    timer:start(
        delay_ms,
        0,
        vim.schedule_wrap(function()
            if not timer:is_closing() then timer:close() end
            if state.live == live then
                state.live = nil
                run_live_diff(state, entry, buf)
            end
        end)
    )
end

local function retained_index(files, previous)
    local renamed
    for i, file in ipairs(files) do
        if file.path == previous.path then return i end
        if file.moved_from == (previous.moved_from or previous.path) or file.path == previous.moved_from then
            renamed = i
        end
    end
    return renamed
end

local function present(state, entry, preview)
    local file = preview or entry.diff
    if entry.error then
        vim.notify(tostring(entry.error), vim.log.levels.ERROR)
        if not state.displayed then
            set_right_buffer(state, nil)
            diff.render(state, nil, "Failed to load " .. vim.fn.strtrans(entry.path))
        end
        return
    end
    if not file then
        if not state.displayed then
            set_right_buffer(state, nil)
            diff.render(state, nil, "Loading " .. vim.fn.strtrans(entry.path) .. "...")
        end
        return
    end

    local abs_path = is_real_file(state, entry, file) and vim.fs.joinpath(state.root, entry.path) or nil
    if not set_right_buffer(state, abs_path) then return show_diff(state, file) end
    if vim.api.nvim_get_current_tabpage() ~= state.diff_tabpage then return end

    local buf = state.right_buf
    local tick = vim.api.nvim_buf_get_changedtick(buf)
    if not lines_equal(vim.api.nvim_buf_get_lines(buf, 0, -1, false), file.right) then
        return schedule_live_diff(state, entry, buf, 0)
    end
    if
        live_matches(state, buf, entry, tick)
        or (file.preview and state.rendered_live and state.rendered_live.tick == tick)
    then
        return
    end
    state.rendered_live = { buf = buf, tick = tick, old_id = entry.old_id, preview = file.preview }
    show_diff(state, file)
end

local function select_file(state, idx, jump)
    cancel_live(state)
    state.rendered_live = nil
    state.current_file_idx = idx
    state.pending_jump = jump
    state.displayed = nil
    present(state, state.files[idx])
end

local function apply(state, files, err)
    if err then
        vim.notify(tostring(err), vim.log.levels.ERROR)
        if not state.operation then M.close() end
        return
    end

    local previous = state.files[state.current_file_idx]
    local retained = previous and retained_index(files, previous)
    local position = previous and state.positions[state.current_file_idx]
    state.files = files
    tree.render(state)
    local target = state.initial
    state.initial = nil
    local initial = target and state.tree:get_node(target.file)
    local visible = state.visible
    if #files == 0 then
        state.current_file_idx = nil
        cancel_live(state)
        state.rendered_live = nil
        set_right_buffer(state, nil)
        diff.render(state, nil)
    elseif initial and initial.file_idx then
        select_file(state, initial.file_idx, target)
    elseif retained then
        state.current_file_idx = retained
        present(state, files[retained])
    else
        local idx = position and visible[math.min(position, #visible)] or visible[1]
        select_file(state, idx or 1)
    end
    tree.highlight_current(state, previous ~= nil)
    state.loader:schedule()
end

local function auto_layout(state)
    local available = vim.o.columns - vim.api.nvim_win_get_width(state.tree_win) - 2
    return available >= 2 * 80 and "split" or "inline"
end

function M.toggle_layout()
    local state = M.state
    if not state.diff_tabpage then return end
    state.layout = state.left_win and "inline" or "split"
    diff.set_layout(state, state.layout)
end

local function attach(state)
    state.group = vim.api.nvim_create_augroup("DifftasticView", {})
    local function teardown()
        dispose(state)
        vim.schedule(function() close_panes(state) end)
    end
    local function detached(event)
        if state.switching then return end
        if event.buf == state.left_buf and not state.left_win then return end
        if event.buf == state.right_scratch_buf and state.right_is_real then return end
        teardown()
    end
    for _, buf in ipairs({ state.tree_buf, state.left_buf, state.right_scratch_buf }) do
        vim.api.nvim_create_autocmd("BufWinLeave", { group = state.group, buffer = buf, callback = detached })
    end
    vim.api.nvim_create_autocmd("WinClosed", {
        group = state.group,
        callback = function(event)
            if not state.switching and tonumber(event.match) == state.right_win then teardown() end
        end,
    })
    vim.api.nvim_create_autocmd("BufWinEnter", {
        group = state.group,
        callback = function(event)
            if
                not state.switching
                and vim.api.nvim_get_current_win() == state.right_win
                and event.buf ~= state.right_buf
            then
                teardown()
            end
        end,
    })
    vim.api.nvim_create_autocmd({ "TextChanged", "TextChangedI", "TextChangedP", "FileChangedShellPost" }, {
        group = state.group,
        callback = function(event)
            local entry = state.files[state.current_file_idx]
            if is_active_real(state, entry, event.buf) then
                schedule_live_diff(state, entry, event.buf, LIVE_DEBOUNCE_MS)
            end
        end,
    })
    vim.api.nvim_create_autocmd("FileType", {
        group = state.group,
        callback = function(event)
            if
                state.right_is_real
                and event.buf == state.right_buf
                and vim.api.nvim_get_current_tabpage() == state.diff_tabpage
            then
                diff.apply_win_opts(state)
            end
        end,
    })
    vim.api.nvim_create_autocmd("WinScrolled", {
        group = state.group,
        callback = function()
            -- The wheel can scroll an unfocused pane without triggering native scrollbind
            if not state.left_win or not state.right_win then return end
            local current = vim.api.nvim_get_current_win()
            for _, win in ipairs({ state.left_win, state.right_win }) do
                if win ~= current and vim.api.nvim_win_is_valid(win) then
                    local change = vim.v.event[tostring(win)]
                    if change and change.topline ~= 0 then
                        vim.api.nvim_win_call(win, function() vim.cmd("normal! " .. IGNORE) end)
                        return
                    end
                end
            end
        end,
    })
    vim.api.nvim_create_autocmd("TabLeave", {
        group = state.group,
        callback = function()
            if vim.api.nvim_get_current_tabpage() == state.diff_tabpage and state.right_is_real then
                cancel_live(state)
                diff.clear_marks(state.right_buf)
                keymaps.detach(state)
            end
        end,
    })
    vim.api.nvim_create_autocmd({ "VimResized", "WinResized", "TabEnter" }, {
        group = state.group,
        callback = function(event)
            if vim.api.nvim_get_current_tabpage() ~= state.diff_tabpage then return end
            if event.event == "TabEnter" and state.right_is_real and vim.api.nvim_buf_is_valid(state.right_buf) then
                keymaps.attach(state, state.right_buf, M)
                local entry, buf = state.files[state.current_file_idx], state.right_buf
                if
                    state.displayed
                    and entry
                    and live_matches(state, buf, entry, vim.api.nvim_buf_get_changedtick(buf))
                then
                    diff.refresh(state, state.displayed, state.displayed)
                elseif entry then
                    schedule_live_diff(state, entry, buf, 0)
                end
            end
            if event.event == "WinResized" and not vim.tbl_contains(vim.v.event.windows, state.tree_win) then return end
            if event.event == "VimResized" then tree.resize(state) end
            diff.set_layout(state, state.layout or auto_layout(state))
        end,
    })
end

--- Load one file's inline hunks without opening a view.
--- @param target string|{ from?: string, to?: string }
--- @param opts { file: string, cwd?: string } Workspace-relative path and directory for jj
--- @param done fun(result: table|nil, err: string|nil)
--- @return function cancel
function M.inline(target, opts, done)
    if not M.config then M.setup() end
    local backend = require("majjit.difftastic.backend")
    return backend.load_file(target, opts.cwd or vim.fn.getcwd(), opts.file, function(file, err)
        if err then return done(nil, err) end
        local ok, result = pcall(diff.hunks, file, M.config.highlight_mode)
        if not ok then return done(nil, tostring(result)) end
        done(result)
    end)
end

--- Open the diff for a jj revset or { from, to } range, defaulting to the working-copy commit.
--- @param target? string|{ from?: string, to?: string }
--- @param opts? { layout?: "inline"|"split", file?: string, line?: integer, side?: "old"|"new" } Workspace-relative file and 1-based source line
function M.open(target, opts)
    if M.state.diff_tabpage then M.close() end

    local cwd = vim.fn.getcwd()
    local root = vim.fs.root(cwd, ".jj")
    if not root then
        vim.notify("Not in a jj workspace", vim.log.levels.ERROR)
        return
    end

    if not M.config then M.setup() end
    local backend = require("majjit.difftastic.backend")
    local state = { files = {}, root = root, cwd = cwd, target = target or "@", config = M.config }
    state.loader = Loader.new(
        state,
        backend,
        function(files, err) apply(state, files, err) end,
        function(entry, preview) present(state, entry, preview) end
    )
    state.layout = opts and opts.layout
    if opts and opts.file then state.initial = { file = opts.file, line = opts.line, side = opts.side } end
    state.original_tabpage = vim.api.nvim_get_current_tabpage()
    vim.cmd.tabnew()
    state.diff_tabpage = vim.api.nvim_get_current_tabpage()
    state.right_buf = vim.api.nvim_get_current_buf()
    local ok, err = pcall(function()
        tree.open(state)
        diff.open(state, state.layout or auto_layout(state))
        keymaps.setup(state, M, tree)
        attach(state)
        local stop, reason = require("majjit.difftastic.watch").start(root, function() state.loader:refresh() end)
        if not stop then error("Cannot watch jj operations: " .. reason, 0) end
        state.stop_watch = stop
    end)
    if not ok then
        dispose(state)
        close_panes(state)
        vim.notify(tostring(err), vim.log.levels.ERROR)
        return
    end
    M.state = state
    state.loader:refresh()
end

--- Close the diff view.
function M.close()
    local state = M.state
    if not state.diff_tabpage then return end
    dispose(state)
    if
        vim.api.nvim_get_current_tabpage() == state.diff_tabpage
        and vim.api.nvim_tabpage_is_valid(state.original_tabpage)
    then
        vim.api.nvim_set_current_tabpage(state.original_tabpage)
    end
    close_panes(state)
end

--- Show a specific file
function M.show_file(idx)
    if not M.state.files[idx] then return end
    select_file(M.state, idx)
    tree.highlight_current(M.state)
    M.state.loader:schedule()
end

local function step_file(delta)
    local state = M.state
    local files = state.visible
    if not files or #files == 0 then return end
    local position = state.positions[state.current_file_idx] or (delta > 0 and 0 or 1)
    local idx = files[(position - 1 + delta) % #files + 1]
    if idx ~= state.current_file_idx then M.show_file(idx) end
end

function M.next_file() step_file(1) end
function M.prev_file() step_file(-1) end

function M.next_hunk()
    if M.state.displayed and diff.next_hunk(M.state) then vim.cmd("normal! zz") end
end

function M.prev_hunk()
    if M.state.displayed and diff.prev_hunk(M.state) then vim.cmd("normal! zz") end
end

--- Go to the file at the current cursor position in an editable buffer.
function M.goto_file()
    local state = M.state
    local win = vim.api.nvim_get_current_win()
    if (win ~= state.right_win and win ~= state.left_win) or not state.displayed then return end
    local file = state.files[state.current_file_idx]
    if file.status == "deleted" then return end

    local cursor = vim.api.nvim_win_get_cursor(win)
    local target_line, col = diff.target_line(state, cursor[1]), cursor[2]
    local filepath = vim.fs.joinpath(state.root, file.path)
    local real_buf = state.right_is_real and state.right_buf or nil

    if vim.api.nvim_tabpage_is_valid(state.original_tabpage) then
        vim.api.nvim_set_current_tabpage(state.original_tabpage)
    end
    if vim.api.nvim_get_current_tabpage() == state.diff_tabpage or (vim.bo.modified and not vim.o.hidden) then
        vim.cmd.tabnew()
    end
    if real_buf and vim.api.nvim_buf_is_valid(real_buf) then
        vim.api.nvim_win_set_buf(0, real_buf)
    else
        vim.cmd.edit({ args = { filepath }, magic = { file = false } })
    end
    M.close()
    -- The file on disk may already be shorter than the displayed snapshot
    target_line = math.min(target_line, vim.api.nvim_buf_line_count(0))
    local line_content = vim.api.nvim_buf_get_lines(0, target_line - 1, target_line, false)[1] or ""
    local target_col = math.min(col, math.max(0, #line_content - 1))
    vim.api.nvim_win_set_cursor(0, { target_line, target_col })
end

return M
