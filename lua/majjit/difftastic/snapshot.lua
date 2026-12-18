local M = {}

-- NUL-delimited so paths can contain whitespace, quotes and newlines
local FILES_TEMPLATE = 'status ++ "\\0" ++ source.path() ++ "\\0" ++ target.path() ++ "\\0" ++ '
    .. 'source.normal_value() ++ "\\0" ++ target.normal_value() ++ "\\0" ++ '
    .. 'if(source.conflict() || target.conflict(), "conflict", '
    .. 'if(source.file_type() == "symlink" || target.file_type() == "symlink", "symlink")) ++ "\\0"'

local STATUSES = {
    modified = "changed",
    added = "created",
    copied = "created",
    removed = "deleted",
    renamed = "created",
}

function M.target(spec)
    if type(spec) == "table" then
        local from, to = spec.from or "@", spec.to or "@"
        return {
            args = { "--from", from, "--to", to },
            left = from,
            right = to,
            heading = "Range",
            label = from .. " → " .. to,
            is_range = true,
        }
    end
    return {
        args = { "-r", spec },
        left = ("roots(%s)-"):format(spec),
        right = ("heads(%s)"):format(spec),
        heading = "Revset",
        label = spec,
        is_range = false,
    }
end

function M.diff_cmd(target, extra)
    local cmd = vim.list_extend({ "diff" }, target.args)
    return vim.list_extend(cmd, extra)
end

-- A fileset limits the listing to its files and skips change counts
function M.commands(target, fileset)
    local commands = {
        metadata = M.diff_cmd(target, { "-T", FILES_TEMPLATE }),
        heads = {
            "log",
            "-G",
            "-n2",
            "-r",
            target.right,
            "-T",
            'if(current_working_copy, "1", "0") ++ "\\n"',
        },
    }
    if not target.is_range then
        -- A single base and head give two distinct commits. Count root() as the empty base.
        commands.endpoints = {
            "log",
            "-G",
            "-n3",
            "-r",
            ("coalesce(%s, root()) | %s"):format(target.left, target.right),
            "-T",
            '"."',
        }
    end
    if fileset then
        vim.list_extend(commands.metadata, { "--", fileset })
    else
        commands.patch =
            M.diff_cmd(target, { "--git", "--context", "0", "--config", "diff.git.show-path-prefix=true" })
    end
    return commands
end

-- jj emits both formats in tree order. Match the exact header instead of splitting paths on spaces.
-- Returns the additions, deletions and the patch position after this file.
local function file_stats(patch, pos, source, target)
    local header = "diff --git a/" .. source .. " b/" .. target .. "\n"
    if patch:sub(pos, pos + #header - 1) ~= header then
        error(("jj patch does not match file list at %s"):format(vim.inspect(target)), 0)
    end
    pos = pos + #header

    local added, removed = 0, 0
    while pos <= #patch and not patch:find("^diff %-%-git ", pos) do
        local line_end = patch:find("\n", pos, true) or #patch
        -- With zero context the two hunk lengths are exactly the removed and added counts
        if patch:find("^@@ %-", pos) then
            local left, right = patch:match("^@@ %-%d+,(%d+) %+%d+,(%d+) ", pos)
            if not (left and right) then
                error(("Invalid jj hunk header for %s"):format(vim.inspect(target)), 0)
            end
            removed = removed + tonumber(left)
            added = added + tonumber(right)
        end
        pos = line_end + 1
    end
    return added, removed, pos
end

local function id(value)
    return value ~= "" and value or nil
end

-- Without a patch the entries have no additions or deletions
function M.parse(outputs)
    local fields = vim.split(outputs.metadata, "\0", { plain = true })
    fields[#fields] = nil
    if #fields % 6 ~= 0 then
        error(("Unexpected jj diff output: %s"):format(vim.inspect(outputs.metadata)), 0)
    end

    local patch, pos, files = outputs.patch, 1, {}
    for i = 1, #fields, 6 do
        local status, source, target, old_id, new_id, kind = unpack(fields, i, i + 5)
        local display_status = STATUSES[status]
        if not display_status then error(("Unknown jj diff status: %s"):format(status), 0) end
        local additions, deletions
        if patch then
            additions, deletions, pos = file_stats(patch, pos, source, target)
        end
        files[#files + 1] = {
            path = target,
            moved_from = status == "renamed" and source or nil,
            status = display_status,
            additions = additions,
            deletions = deletions,
            old_id = id(old_id),
            new_id = id(new_id),
            conflict = kind == "conflict" or nil,
            symlink = kind == "symlink" or nil,
        }
    end
    if patch and pos <= #patch then error("jj patch contains files missing from the file list", 0) end
    return files, outputs.endpoints ~= nil and #outputs.endpoints > 2, outputs.heads == "1\n"
end

return M
