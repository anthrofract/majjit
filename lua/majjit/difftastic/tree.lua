--- File tree sidebar using nui.nvim.
local M = {}

local NuiTree = require("nui.tree")
local NuiLine = require("nui.line")
local snapshot = require("majjit.difftastic.snapshot")

local MIN_WIDTH = 16
local DEFAULT_ICON = ""
local has_devicons, devicons = pcall(require, "nvim-web-devicons")

local GLYPHS = {
    branch = "│ ",
    expanded = "",
    collapsed = "",
    file = "  ",
    added = "+",
    deleted = "-",
    changed = "●",
    renamed = "➜",
}

M.header_lines = 3

--- Get file icon from nvim-web-devicons if available.
--- @param filename string
--- @param cfg table Tree configuration
--- @return string icon
--- @return string|nil highlight_group
local function get_file_icon(filename, cfg)
    if cfg.icons.enable and has_devicons then
        local icon, hl = devicons.get_icon(filename, nil, { default = true })
        return icon or DEFAULT_ICON, hl
    end
    return DEFAULT_ICON, nil
end

local function status_icon(node)
    if node.moved_from then
        return GLYPHS.renamed, "DifftTreeRenamed"
    end
    if node.status == "created" then
        return GLYPHS.added, "DifftTreeAdded"
    end
    if node.status == "deleted" then
        return GLYPHS.deleted, "DifftTreeDeleted"
    end
    if node.additions > 0 or node.deletions > 0 then
        return GLYPHS.changed, "DifftTreeModified"
    end
    return " ", "DifftTreeMuted"
end

local function append_stat_chip(line, additions, deletions)
    line:append("+" .. additions, "DiffAdded")
    line:append(" ")
    line:append("-" .. deletions, "DiffRemoved")
end

-- A path can be both a deleted file and an added directory in one diff
local function build_tree(files)
    local root = { path = "", children = {}, additions = 0, deletions = 0 }
    local dirs = {}
    for idx, file in ipairs(files) do
        local parent = root
        for part in file.path:gmatch("[^/]+/") do
            local path = parent.path .. part
            if not dirs[path] then
                local dir =
                    { path = path, name = part:sub(1, -2), is_dir = true, children = {}, additions = 0, deletions = 0 }
                dirs[path] = dir
                table.insert(parent.children, dir)
            end
            parent = dirs[path]
            parent.additions = parent.additions + file.additions
            parent.deletions = parent.deletions + file.deletions
        end
        root.additions = root.additions + file.additions
        root.deletions = root.deletions + file.deletions
        table.insert(parent.children, {
            path = file.path,
            name = file.path:sub(#parent.path + 1),
            file_idx = idx,
            status = file.status,
            moved_from = file.moved_from,
            additions = file.additions,
            deletions = file.deletions,
        })
    end
    return root
end

local function collapse(dir)
    while #dir.children == 1 and dir.children[1].is_dir do
        dir = dir.children[1]
    end
    return dir
end

local function nodes(parent, tree)
    local children = parent.children
    table.sort(children, function(a, b)
        if a.is_dir ~= b.is_dir then return a.is_dir end
        return a.name:lower() < b.name:lower()
    end)
    for i, child in ipairs(children) do
        local nested
        if child.is_dir then
            child = collapse(child)
            child.name = child.path:sub(#parent.path + 1, -2)
            nested = nodes(child, tree)
            child.children = nil
        end
        child.name = vim.fn.strtrans(child.name)
        local node = NuiTree.Node(child, nested)
        if child.is_dir then
            local old = tree:get_node(child.path)
            if not old or old:is_expanded() then node:expand() end
        end
        children[i] = node
    end
    return children
end

local function prepare_node(node, cfg)
    local line = NuiLine()
    local depth = node:get_depth()

    for _ = 1, depth - 1 do
        line:append(GLYPHS.branch, "DifftTreeIndent")
    end

    if node.is_dir then
        line:append(node:is_expanded() and GLYPHS.expanded or GLYPHS.collapsed, "DifftTreeChevron")
        line:append(" ", "DifftTreeMuted")
    else
        line:append(GLYPHS.file, "DifftTreeMuted")
    end

    local marker, marker_hl = status_icon(node)
    line:append(marker .. " ", marker_hl)

    local icon, icon_hl
    if node.is_dir then
        icon = node:is_expanded() and cfg.icons.dir_open or cfg.icons.dir_closed
        icon_hl = "DifftDirectory"
    else
        icon, icon_hl = get_file_icon(node.name, cfg)
    end
    line:append(icon .. " ", icon_hl)

    if node.moved_from then
        line:append(vim.fn.strtrans(node.moved_from), "DifftTreePathMuted")
        line:append(" → ", "DifftTreeMuted")
        line:append(node.name, "DifftFileAdded")
    elseif node.is_dir then
        line:append(node.name, "DifftTreeDirectory")
        return line
    else
        line:append(node.name, "DifftTreeFile")
    end

    line:append("  ")
    append_stat_chip(line, node.additions, node.deletions)

    return line
end

--- Render the header with totals.
--- @param state table Plugin state
--- @param total_add number Total additions
--- @param total_del number Total deletions
local function render_header(state, total_add, total_del)
    local title, range, stats = NuiLine(), NuiLine(), NuiLine()
    title:append("Difftastic", "DifftTreeTitle")

    local target = snapshot.target(state.target)
    range:append(target.heading, "DifftTreeMuted")
    range:append("  ")
    range:append(vim.fn.strtrans(target.label), "DifftTreeRange")

    stats:append("~" .. #state.files, "DiffChanged")
    stats:append(" ")
    append_stat_chip(stats, total_add, total_del)

    local ns = vim.api.nvim_create_namespace("difft-tree-header")
    vim.api.nvim_buf_clear_namespace(state.tree_buf, ns, 0, M.header_lines)
    title:render(state.tree_buf, ns, 1)
    range:render(state.tree_buf, ns, 2)
    stats:render(state.tree_buf, ns, 3)
end

local function sidebar_width(max_width)
    local width, limit = MIN_WIDTH, math.max(MIN_WIDTH, max_width)
    for i = 1, vim.fn.line("$") do
        width = math.max(width, vim.fn.strdisplaywidth(vim.fn.getline(i)) + 1)
        if width >= limit then return limit end
    end
    return width
end

function M.resize(state)
    local win = state.tree_win
    local width = vim.api.nvim_win_call(win, function()
        return sidebar_width(state.config.tree.width)
    end)
    if vim.api.nvim_win_get_width(win) ~= width then vim.api.nvim_win_set_width(win, width) end
end

local function render_nodes(state)
    state.tree:render(M.header_lines + 1)
    -- Nui can redraw just one subtree, so index the whole visible tree separately
    local visible, positions = {}, {}
    local function walk(parent)
        for _, node in ipairs(state.tree:get_nodes(parent)) do
            if node.file_idx then
                visible[#visible + 1] = node.file_idx
                positions[node.file_idx] = #visible
            elseif node:is_expanded() then
                walk(node:get_id())
            end
        end
    end
    walk()
    state.visible, state.positions = visible, positions
    M.resize(state)
end

function M.open(state)
    vim.cmd("topleft vertical " .. MIN_WIDTH .. " new")
    state.tree_win = vim.api.nvim_get_current_win()
    state.tree_buf = vim.api.nvim_get_current_buf()

    local opts = vim.wo[state.tree_win][0]
    opts.number = false
    opts.relativenumber = false
    opts.signcolumn = "no"
    opts.winfixwidth = true
    opts.wrap = false
    opts.cursorline = true
    opts.scrollbind = false
    opts.cursorbind = false
    opts.foldcolumn = "0"
    opts.list = false
    opts.winhl = table.concat({
        "Normal:DifftTreeNormal",
        "NormalNC:DifftTreeNormal",
        "EndOfBuffer:DifftTreeEndOfBuffer",
        "CursorLine:DifftTreeCursorLine",
    }, ",")

    vim.bo[state.tree_buf].buftype = "nofile"
    vim.bo[state.tree_buf].swapfile = false
    vim.bo[state.tree_buf].filetype = "difft-tree"
    vim.bo[state.tree_buf].modifiable = true

    vim.api.nvim_buf_set_lines(state.tree_buf, 0, -1, false, { "Loading diff..." })
    state.tree = NuiTree({
        bufnr = state.tree_buf,
        buf_options = { bufhidden = "wipe" },
        prepare_node = function(node) return prepare_node(node, state.config.tree) end,
        get_node_id = function(node) return node.path end,
    })
end

function M.select(state, line)
    local node = state.tree:get_node(line)
    if not node then return end
    if node.file_idx then return node.file_idx end
    if node:is_expanded() then
        node:collapse()
    else
        node:expand()
    end
    render_nodes(state)
    state.loader:schedule()
end

--- Render (or re-render) the tree from state.files, keeping directory
--- expansion, the cursor node and the scroll position of the tree window.
--- @param state table Plugin state
function M.render(state)
    local win = state.tree_win
    local view, cursor_id
    if win and vim.api.nvim_win_is_valid(win) and vim.api.nvim_win_get_buf(win) == state.tree_buf then
        view = vim.api.nvim_win_call(win, vim.fn.winsaveview)
        local node = state.tree:get_node(view.lnum)
        cursor_id = node and node:get_id()
    end

    local root = build_tree(state.files)
    state.tree:set_nodes(nodes(collapse(root), state.tree))

    vim.bo[state.tree_buf].readonly = false
    vim.bo[state.tree_buf].modifiable = true
    -- Header and tree replace their previous lines in place.
    render_header(state, root.additions, root.deletions)
    render_nodes(state)

    if view then
        local linenr = cursor_id and select(2, state.tree:get_node(cursor_id))
        view.lnum = math.min(linenr or view.lnum, vim.api.nvim_buf_line_count(state.tree_buf))
        vim.api.nvim_win_call(win, function()
            vim.fn.winrestview(view)
        end)
    end
end

--- Highlight the current file's line; move the tree cursor there unless preserve_cursor.
--- @param state table Plugin state
--- @param preserve_cursor? boolean
function M.highlight_current(state, preserve_cursor)
    if not state.tree or not state.tree_buf then return end

    local ns = vim.api.nvim_create_namespace("difft-tree-current")
    vim.api.nvim_buf_clear_namespace(state.tree_buf, ns, M.header_lines, -1)

    local file = state.files[state.current_file_idx]
    local linenr = file and select(2, state.tree:get_node(file.path))
    if not linenr then return end

    vim.api.nvim_buf_set_extmark(state.tree_buf, ns, linenr - 1, 0, { end_row = linenr, hl_group = "DifftTreeCurrent" })
    if not preserve_cursor and state.tree_win and vim.api.nvim_win_is_valid(state.tree_win) then
        vim.api.nvim_win_set_cursor(state.tree_win, { linenr, 0 })
    end
end

return M
