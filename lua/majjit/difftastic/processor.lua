local M = {}

local function lines(data)
    local result = vim.split(data, "\r?\n")
    if result[#result] == "" then result[#result] = nil end
    return result
end

local ATOM_HIGHLIGHTS = { string = true, comment = true }

-- Keep only sorted, disjoint byte spans for lines with changes
local function collect(target, side, source, atom_lines)
    if not side or #side.changes == 0 then return true end
    local text = source[side.line_number + 1]
    local spans, atom = {}, true
    table.sort(side.changes, function(a, b) return a.start < b.start end)
    for _, change in ipairs(side.changes) do
        -- Difftastic can transcode non-UTF-8 inputs, invalidating byte offsets
        if
            not text
            or change["end"] > #text
            or (change.content and text:find(change.content, change.start + 1, true) ~= change.start + 1)
        then
            return false
        end
        if not ATOM_HIGHLIGHTS[change.highlight] then atom = false end
        local last = spans[#spans]
        if last and last["end"] >= change.start then
            last["end"] = math.max(last["end"], change["end"])
        else
            spans[#spans + 1] = { start = change.start, ["end"] = change["end"] }
        end
    end
    target[side.line_number] = spans
    if atom then atom_lines[side.line_number] = true end
    return true
end

-- Difftastic treats multiline strings and comments as single AST atoms; re-diff them line-by-line
local function refine_atom_hunks(file, atom_left, atom_right)
    local aligned = file.aligned_lines
    local function is_atom_pair(pair)
        local old, new = pair[1], pair[2]
        if old and new and not file.removed[old] and not file.added[new] then return false end
        local old_ok = not old or not file.removed[old] or atom_left[old]
        local new_ok = not new or not file.added[new] or atom_right[new]
        return old_ok and new_ok
    end

    local refined, i = {}, 1
    while i <= #aligned do
        if not is_atom_pair(aligned[i]) then
            refined[#refined + 1] = aligned[i]
            i = i + 1
        else
            local start, old_nums, new_nums, has_atom = i, {}, {}, false
            while i <= #aligned and is_atom_pair(aligned[i]) do
                local old, new = aligned[i][1], aligned[i][2]
                if old then
                    old_nums[#old_nums + 1] = old
                    has_atom = has_atom or atom_left[old] == true
                end
                if new then
                    new_nums[#new_nums + 1] = new
                    has_atom = has_atom or atom_right[new] == true
                end
                i = i + 1
            end

            local should_refine = has_atom
                and #old_nums > 0
                and #new_nums > 0
                and (#old_nums > 1 or #new_nums > 1 or file.left[old_nums[1] + 1] == file.right[new_nums[1] + 1])

            if not should_refine then
                for k = start, i - 1 do
                    refined[#refined + 1] = aligned[k]
                end
            else
                local old_lines, new_lines = {}, {}
                for k, ln in ipairs(old_nums) do
                    file.removed[ln] = nil
                    old_lines[k] = file.left[ln + 1]
                end
                for k, ln in ipairs(new_nums) do
                    file.added[ln] = nil
                    new_lines[k] = file.right[ln + 1]
                end

                local oi, ni = 1, 1
                local function emit_context(until_oi)
                    while oi <= until_oi do
                        refined[#refined + 1] = { old_nums[oi], new_nums[ni] }
                        oi, ni = oi + 1, ni + 1
                    end
                end

                local old_text = table.concat(old_lines, "\n") .. "\n"
                local new_text = table.concat(new_lines, "\n") .. "\n"
                for _, hunk in
                    ipairs(vim.text.diff(old_text, new_text, { algorithm = "patience", result_type = "indices" }))
                do
                    emit_context(hunk[2] == 0 and hunk[1] or hunk[1] - 1)
                    local paired = math.min(hunk[2], hunk[4])
                    for _ = 1, paired do
                        local ol, nl = old_nums[oi], new_nums[ni]
                        refined[#refined + 1] = { ol, nl }
                        file.removed[ol] = { { start = 0, ["end"] = #file.left[ol + 1] } }
                        file.added[nl] = { { start = 0, ["end"] = #file.right[nl + 1] } }
                        oi, ni = oi + 1, ni + 1
                    end
                    for _ = paired + 1, hunk[2] do
                        refined[#refined + 1] = { old_nums[oi], nil }
                        oi = oi + 1
                    end
                    for _ = paired + 1, hunk[4] do
                        refined[#refined + 1] = { nil, new_nums[ni] }
                        ni = ni + 1
                    end
                end
                emit_context(#old_nums)
            end
        end
    end
    file.aligned_lines = refined
end

local function structural_alignment(file, diff)
    local atom_left, atom_right = {}, {}
    for _, chunk in ipairs(diff.chunks) do
        for _, line in ipairs(chunk) do
            if
                not collect(file.removed, line.lhs, file.left, atom_left)
                or not collect(file.added, line.rhs, file.right, atom_right)
            then
                file.removed, file.added = {}, {}
                return false
            end
        end
    end
    -- Difftastic appends a newline and includes the resulting EOF in its alignment
    local aligned = diff.aligned_lines
    for i = #aligned, 1, -1 do
        local pair = aligned[i]
        if pair[1] == #file.left then pair[1] = nil end
        if pair[2] == #file.right then pair[2] = nil end
        if pair[1] and pair[2] then break end
        if not pair[1] and not pair[2] then table.remove(aligned, i) end
    end
    file.aligned_lines = aligned
    if next(atom_left) or next(atom_right) then refine_atom_hunks(file, atom_left, atom_right) end
    return true
end

-- Difftastic omits alignment for empty sides and files without structural changes
local function text_alignment(file, old, new)
    local pairs = file.aligned_lines
    if #file.left == 0 or #file.right == 0 then
        local side = #file.left == 0 and 2 or 1
        for i = 1, math.max(#file.left, #file.right) do
            pairs[i] = { [side] = i - 1 }
        end
        return
    end
    local left, right = 0, 0
    local function context(until_left)
        while left < until_left do
            pairs[#pairs + 1] = { left, right }
            left, right = left + 1, right + 1
        end
    end
    if old ~= new then
        for _, hunk in ipairs(vim.text.diff(old, new, { result_type = "indices" })) do
            context(hunk[2] == 0 and hunk[1] or hunk[1] - 1)
            for _ = 1, hunk[2] do
                pairs[#pairs + 1] = { left }
                left = left + 1
            end
            for _ = 1, hunk[4] do
                pairs[#pairs + 1] = { nil, right }
                right = right + 1
            end
        end
    end
    context(#file.left)
end

function M.process(entry, json, old, new)
    local file = {
        path = entry.path,
        moved_from = entry.moved_from,
        aligned_lines = {},
        removed = {},
        added = {},
    }
    if old:find("\0", 1, true) or new:find("\0", 1, true) then
        file.message = "-- Binary file --"
        return file
    end
    file.left, file.right = lines(old), lines(new)
    if json and json ~= "" then
        local decoded = vim.json.decode(json, { luanil = { object = true, array = true } })
        local files = vim.islist(decoded) and decoded or type(decoded) == "table" and { decoded } or nil
        if not files then error("Expected difftastic JSON output", 0) end
        for _, diff in ipairs(files) do
            if diff.path == entry.path then
                file.language = diff.language
                if diff.language == "Binary" then
                    file.message = "-- Binary file --"
                    return file
                end
                if diff.aligned_lines and #diff.aligned_lines > 0 and structural_alignment(file, diff) then
                    return file
                end
                break
            end
        end
    end
    text_alignment(file, old, new)
    return file
end

return M
