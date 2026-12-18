local M = {}

local function heads_path(root)
    local dir = vim.fs.joinpath(root, ".jj")
    local repo = vim.fs.joinpath(dir, "repo")
    if vim.fn.filereadable(repo) == 1 then
        -- Linked workspaces store the repo path relative to their .jj directory
        repo = vim.fn.readfile(repo, "", 1)[1]
        if not repo:match("^/") and not repo:match("^%a:[/\\]") then
            repo = vim.fs.joinpath(dir, repo)
        end
    end
    return vim.fs.joinpath(repo, "op_heads", "heads")
end

function M.start(root, refresh)
    local path = heads_path(root)
    local watcher = assert(vim.uv.new_fs_event())
    local timer = assert(vim.uv.new_timer())
    local function stop()
        if watcher:is_closing() then return end
        watcher:close()
        timer:close()
    end
    local notify = vim.schedule_wrap(function()
        if not watcher:is_closing() then refresh() end
    end)
    local ok, err = watcher:start(path, {}, function(error, name)
        if error then
            stop()
            vim.schedule(function() vim.notify("Live diff stopped: " .. error, vim.log.levels.ERROR) end)
        elseif name ~= "lock" then
            timer:start(100, 0, notify)
        end
    end)
    if not ok then
        stop()
        return nil, err
    end
    return stop
end

return M
