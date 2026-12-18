--- Tree-sitter syntax highlighting projected onto the inline diff buffer.
local M = {}

--- Captures that carry no highlight.
local SKIP = { spell = true, nospell = true, conceal = true }

local aliases = { ["C++"] = "cpp", Shell = "bash" }

local function available(lang)
    local ok, loaded = pcall(vim.treesitter.language.add, lang)
    return ok and loaded
end

function M.language(file)
    local contents = #file.right > 0 and file.right or file.left
    local ft = vim.filetype.match({ filename = file.path, contents = contents })
    local lang = ft and vim.treesitter.language.get_lang(ft)
    if lang and available(lang) then return lang end
    if file.language then
        local detected = aliases[file.language] or file.language:lower()
        if detected ~= lang and available(detected) then return detected end
    end
end

function M.project(lang, lines, target, highlight)
    if not next(target) then return end
    local first, last = #lines, 0
    for row in pairs(target) do
        first, last = math.min(first, row), math.max(last, row + 1)
    end
    local text = table.concat(lines, "\n") .. "\n"
    local ok, parser = pcall(vim.treesitter.get_string_parser, text, lang)
    if not ok then return end
    parser:parse(true)

    parser:for_each_tree(function(tree, ltree)
        local tree_lang = ltree:lang()
        local query_ok, query = pcall(vim.treesitter.query.get, tree_lang, "highlights")
        if not query_ok or not query then
            return
        end

        for id, node, metadata in query:iter_captures(tree:root(), text, first, last) do
            local name = query.captures[id]
            if name:sub(1, 1) ~= "_" and not SKIP[name] then
                local hl_group = "@" .. name .. "." .. tree_lang
                -- Preserve capture ordering below the diff backgrounds
                local priority = tonumber(metadata.priority or metadata[id] and metadata[id].priority) or 100
                local sr, sc, _, er, ec = unpack(vim.treesitter.get_range(node, text, metadata[id]))
                for r = math.max(sr, first), math.min(er, last - 1) do
                    local line = target[r]
                    if line then
                        local start_col = r == sr and sc or 0
                        local end_col = r == er and ec or #lines[r + 1]
                        if start_col < end_col then
                            highlight(line, start_col, end_col, hl_group, math.max(0, math.min(priority - 10, 99)))
                        end
                    end
                end
            end
        end
    end)
end

--- Context and additions use the new syntax; only deletions use the old syntax
function M.highlight(lang, file, old, new, highlight)
    M.project(lang, file.right, new, highlight)
    M.project(lang, file.left, old, highlight)
end

return M
