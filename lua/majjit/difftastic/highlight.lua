--- Highlight group definitions.
local M = {}

--- Opacity of changed text backgrounds
M.bg_opacity = 0.15

local function rgb(color)
    if type(color) == "number" then return color, color, color end
    return tonumber(color:sub(2, 3), 16), tonumber(color:sub(4, 5), 16), tonumber(color:sub(6, 7), 16)
end

--- Blend two colors with a given alpha.
--- @param fg string|number Foreground hex color or grayscale level (0-255)
--- @param bg string Background hex color
--- @param alpha number Blend factor (0 = all bg, 1 = all fg)
--- @return string Blended hex color
local function blend(fg, bg, alpha)
    local fg_r, fg_g, fg_b = rgb(fg)
    local bg_r, bg_g, bg_b = rgb(bg)

    local r = math.floor(fg_r * alpha + bg_r * (1 - alpha))
    local g = math.floor(fg_g * alpha + bg_g * (1 - alpha))
    local b = math.floor(fg_b * alpha + bg_b * (1 - alpha))

    return string.format("#%02x%02x%02x", r, g, b)
end

--- Emphasize a line background color for changed token spans.
--- @param bg string Hex color
--- @return string Emphasized hex color
local function emphasize(bg)
    local r, g, b = rgb(bg)
    local dark = vim.o.background == "dark"
    local function step(c)
        if dark then return math.min(255, math.floor(c * 1.35 + 8)) end
        return math.max(0, math.floor(255 - (255 - c) * 1.6 - 14))
    end
    return string.format("#%02x%02x%02x", step(r), step(g), step(b))
end

local function get_color(name, attr)
    local color = vim.api.nvim_get_hl(0, { name = name, link = false })[attr]
    return color and string.format("#%06x", color) or nil
end

local function token_bg(line_group, fg, normal_bg)
    local bg = get_color(line_group, "bg")
    if bg and bg ~= normal_bg then return emphasize(bg) end
    return blend(fg, normal_bg, M.bg_opacity)
end

--- Linked highlight definitions (inherit from colorscheme)
--- @type table<string, vim.api.keyset.highlight>
M.linked = {
    DifftAddedLine = { link = "DiffAdd" },
    DifftRemovedLine = { link = "DiffDelete" },

    -- Tree highlights
    DifftFileAdded = { link = "Added" },
    DifftDirectory = { link = "Directory" },
    DifftTreeDirectory = { link = "Directory" },
    DifftTreeAdded = { link = "Added" },
    DifftTreeDeleted = { link = "Removed" },
    DifftTreeRenamed = { link = "Directory" },
}

--- Apply all highlight groups.
--- @param overrides table<string, vim.api.keyset.highlight> User overrides
local function apply_highlights(overrides)
    -- Setup linked highlights
    for name, default in pairs(M.linked) do
        vim.api.nvim_set_hl(0, name, overrides[name] or default)
    end

    -- Setup derived highlights
    local normal_bg = get_color("Normal", "bg") or "#1a1b26"
    local normal_fg = get_color("Normal", "fg") or "#c0caf5"
    local comment_fg = get_color("Comment", "fg") or "#565f89"
    local added_fg = get_color("Added", "fg") or "#9ece6a"
    local removed_fg = get_color("Removed", "fg") or "#f7768e"
    local changed_fg = get_color("Changed", "fg") or get_color("Identifier", "fg") or "#7aa2f7"

    local added_bg = token_bg("DifftAddedLine", added_fg, normal_bg)
    local removed_bg = token_bg("DifftRemovedLine", removed_fg, normal_bg)
    local filler_fg = blend(vim.o.background == "dark" and 255 or 0, normal_bg, 0.075)
    local tree_cursor_bg = vim.api.nvim_get_hl(0, { name = "CursorLine", link = false }).bg
    local tree_panel_bg = blend(normal_fg, normal_bg, 0.03)

    local derived = {
        -- Background highlights
        DifftAdded = { bg = added_bg },
        DifftRemoved = { bg = removed_bg },
        DifftTreeCurrent = { bg = blend(normal_fg, normal_bg, 0.10), bold = true },
        DifftTreeNormal = { bg = tree_panel_bg },
        DifftTreeCursorLine = { bg = tree_cursor_bg },
        DifftTreeEndOfBuffer = { fg = tree_panel_bg, bg = tree_panel_bg },
        DifftTreeTitle = { fg = normal_fg, bold = true },
        DifftTreeMuted = { fg = comment_fg },
        DifftTreeIndent = { fg = comment_fg },
        DifftTreeChevron = { fg = comment_fg },
        DifftTreeFile = { fg = normal_fg },
        DifftTreePathMuted = { fg = comment_fg },
        DifftTreeRange = { fg = changed_fg },
        DifftTreeModified = { fg = changed_fg, bold = true },
        -- Foreground highlights
        DifftAddedFg = { fg = added_fg, bold = true },
        DifftRemovedFg = { fg = removed_fg, bold = true },
        DifftFiller = { fg = filler_fg },
    }

    for name, default in pairs(derived) do
        local override = overrides[name] or {}
        local hl = override.link and override or vim.tbl_extend("force", default, override)
        vim.api.nvim_set_hl(0, name, hl)
    end
end

--- Setup highlight groups with optional overrides.
--- @param overrides table<string, vim.api.keyset.highlight>|nil User overrides
function M.setup(overrides)
    overrides = overrides or {}

    -- Apply highlights now
    apply_highlights(overrides)

    local group = vim.api.nvim_create_augroup("DifftHighlights", {})
    local function refresh() apply_highlights(overrides) end
    vim.api.nvim_create_autocmd("ColorScheme", { group = group, callback = refresh })
    vim.api.nvim_create_autocmd("OptionSet", { group = group, pattern = "background", callback = refresh })
end

return M
