local async = vim.async
local snapshot = require("majjit.difftastic.snapshot")
local processor = require("majjit.difftastic.processor")
local M = {}

local function start(done, work)
    local task = async.run(work)
    task:on_complete(vim.schedule_wrap(function(err, result)
        if done then done(result, err and tostring(err)) end
    end))
    return function()
        done = nil
        task:close()
    end
end

local LOCAL_TRUNK =
    [[revset-aliases."local_trunk()"='coalesce(bookmarks(exact:"main"), bookmarks(exact:"master"), bookmarks(exact:"trunk"), trunk())']]

local function jj(view, args, env)
    local cmd = vim.list_extend({ "jj", "--ignore-working-copy", "--at-op", view.operation, "--color=never" }, args)
    -- Keep all --config flags after the subcommand (clap replaces pre-subcommand values)
    local at = #cmd + 1
    for i, arg in ipairs(cmd) do
        if arg == "--" then
            at = i
            break
        end
    end
    table.insert(cmd, at, LOCAL_TRUNK)
    table.insert(cmd, at, "--config")
    local result = async.await(3, vim.system, cmd, { cwd = view.cwd, env = env })
    if result.signal ~= 0 then error("jj terminated by signal " .. result.signal, 0) end
    if result.code ~= 0 then error(vim.trim(result.stderr), 0) end
    return result.stdout
end

-- Let jj reap its external tool and clean up its checkout even if the view moves on
local tools = async.semaphore(4)
local function run_tool(view, args, env)
    tools:acquire()
    local task = async.run(jj, view, args, env):detach()
    task:on_complete(function() tools:release() end)
    return async.await(task)
end

local function write_temp(content)
    local fd, path = assert(vim.uv.fs_mkstemp(vim.fs.joinpath(vim.uv.os_tmpdir(), "difftastic-XXXXXX")))
    local ok, err = pcall(vim.uv.fs_write, fd, content)
    vim.uv.fs_close(fd)
    if not ok then
        vim.uv.fs_unlink(path)
        error(err, 0)
    end
    return path
end

local function run_difft(view, entry, old_text, new_text, text)
    local old_path, new_path
    local function cleanup()
        if old_path then vim.uv.fs_unlink(old_path) end
        if new_path then vim.uv.fs_unlink(new_path) end
    end
    tools:acquire()
    local task = async
        .run(function()
            old_path = write_temp(old_text)
            new_path = write_temp(new_text)
            local result = async.await(
                3,
                vim.system,
                { "difft", "--", entry.path, old_path, "0", "100644", new_path, "0", "100644" },
                {
                    cwd = view.cwd,
                    env = {
                        DFT_UNSTABLE = "yes",
                        DFT_DISPLAY = "json",
                        DFT_OVERRIDE = text and "*:text" or nil,
                    },
                }
            )
            if result.signal ~= 0 then error("difft terminated by signal " .. result.signal, 0) end
            if result.code ~= 0 then error(vim.trim(result.stderr), 0) end
            return result.stdout
        end)
        :detach()
    task:on_complete(function()
        cleanup()
        tools:release()
    end)
    return async.await(task)
end

local function pattern(path)
    return 'root-file:"'
        .. path:gsub('[%c"\\]', function(c)
            if c == '"' or c == "\\" then return "\\" .. c end
            return ("\\x%02x"):format(c:byte())
        end)
        .. '"'
end

local function read_side(view, path, side, symlink)
    if view.merged or symlink then
        -- file show needs a single revision and skips symbolic links
        return run_tool(
            view,
            snapshot.diff_cmd(view.target, {
                "--config",
                'merge-tools.cat.diff-invocation-mode="file-by-file"',
                "--config",
                'merge-tools.cat.diff-args=["$' .. side .. '"]',
                "--tool",
                "cat",
                "--",
                path,
            })
        )
    end
    local rev = side == "left" and view.target.left or view.target.right
    return jj(view, { "file", "show", "-r", rev, "--", path })
end

-- Returns the structural loader and, when difftastic compares both sides, a text-only loader.
-- Both run inside a task. The structural loader owns both reads; the text loader only observes them.
local function loaders(view, entry)
    local path = pattern(entry.path)
    local compare = entry.status == "changed" and not entry.symlink and (entry.conflict or entry.old_id ~= entry.new_id)
    local left, right
    local function render(text)
        local json
        if compare or (view.overrides and not entry.symlink) then
            json = run_tool(view, snapshot.diff_cmd(view.target, { "--tool", "difft", "--", path }), {
                DFT_UNSTABLE = "yes",
                DFT_DISPLAY = "json",
                DFT_OVERRIDE = text and "*:text" or nil,
            })
        end
        local old_text = left and async.await(left) or ""
        entry.old_text = old_text
        return processor.process(entry, json, old_text, right and async.await(right) or "")
    end

    local function structural()
        if entry.status ~= "created" then left = async.run(read_side, view, path, "left", entry.symlink) end
        if entry.status ~= "deleted" then right = async.run(read_side, view, path, "right", entry.symlink) end
        return render(false)
    end
    return structural, compare and function() return render(true) end or nil
end

local function load(view, entry, done)
    local structural, text = loaders(view, entry)
    local cancel = start(done, structural)
    return cancel, text and function(ready) return start(ready, text) end or nil
end

local function diff_live(view, entry, new_text, done)
    return start(done, function()
        local old_text = entry.old_text
        if old_text == nil then
            old_text = entry.status == "created" and "" or read_side(view, pattern(entry.path), "left", false)
            entry.old_text = old_text
        end
        if old_text:find("\0", 1, true) or new_text:find("\0", 1, true) then
            return processor.process(entry, nil, old_text, new_text)
        end
        local json
        if (old_text ~= new_text and old_text ~= "" and new_text ~= "") or view.overrides then
            json = run_difft(view, entry, old_text, new_text, false)
        end
        return processor.process(entry, json, old_text, new_text)
    end)
end

-- Pin every later jj call to the current operation
local function open(spec, cwd)
    local view = { target = snapshot.target(spec), cwd = cwd, operation = "@" }
    view.operation = vim.trim(jj(view, { "op", "log", "-G", "-n1", "-T", "id" }))
    return view
end

local function list(view, fileset)
    local tasks, outputs = {}, {}
    for key, args in pairs(snapshot.commands(view.target, fileset)) do
        tasks[key] = async.run(jj, view, args)
    end
    for key, task in pairs(tasks) do
        outputs[key] = async.await(task)
    end
    local files, merged, working_copy = snapshot.parse(outputs)
    view.merged = merged
    view.working_copy = working_copy
    for key in pairs(vim.uv.os_environ()) do
        if key:match("^DFT_OVERRIDE") then
            view.overrides = true
            break
        end
    end
    return files
end

function M.start_diff(target, cwd, previous, done)
    return start(done, function()
        local view = open(target, cwd)
        if view.operation == previous then return { unchanged = true } end

        local files = list(view)
        for _, entry in ipairs(files) do
            entry.load = function(callback) return load(view, entry, callback) end
            entry.diff_live = function(new_text, callback) return diff_live(view, entry, new_text, callback) end
        end
        return { operation = view.operation, files = files, working_copy = view.working_copy }
    end)
end

-- Load the structural diff of one workspace-root-relative path changed by target
function M.load_file(target, cwd, path, done)
    return start(done, function()
        local view = open(target, cwd)
        for _, entry in ipairs(list(view, pattern(path))) do
            if entry.path == path then
                local structural = loaders(view, entry)
                return structural()
            end
        end
        error(("%s has no changes in %s"):format(vim.inspect(path), view.target.label), 0)
    end)
end

return M
