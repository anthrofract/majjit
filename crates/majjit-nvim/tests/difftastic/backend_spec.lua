local backend = require("majjit.difftastic.backend")

describe("jj backend", function()
    local root, repo

    local function jj(...)
        local result = vim.system({ "jj", "--color=never", ... }, { cwd = repo }):wait()
        assert(result.code == 0, result.stderr)
        return vim.trim(result.stdout)
    end

    -- Snapshot the working copy, since the backend never does
    local function snapshot()
        return jj("log", "--no-graph", "-r", "@", "-T", "change_id")
    end

    -- Start a commit on parents, write (or delete with false) files and return its change id
    local function change(parents, message, files)
        jj("new", "-m", message, unpack(parents))
        for path, lines in pairs(files) do
            if lines then
                vim.fn.writefile(lines, repo .. "/" .. path)
            else
                os.remove(repo .. "/" .. path)
            end
        end
        return snapshot()
    end

    local function await(start)
        local done, value, err = false, nil, nil
        start(function(...)
            done, value, err = true, ...
        end)
        assert.is_true(vim.wait(10000, function() return done end))
        return value, err
    end

    local function diff(revset, previous, cwd)
        return await(function(done) return backend.start_diff(revset, cwd or repo, previous, done) end)
    end

    local function load_file(path, cwd)
        return await(function(done) return backend.load_file("@", cwd or repo, path, done) end)
    end

    local function files(result)
        local by_path = {}
        for _, entry in ipairs(result.files) do
            by_path[entry.path] = entry
        end
        return by_path
    end

    before_each(function()
        root = vim.fn.tempname()
        repo = root .. "/repo"
        vim.fn.mkdir(repo, "p")
        jj("git", "init", "--no-colocate")
    end)

    after_each(function()
        vim.fn.delete(root, "rf")
    end)

    it("lists change counts and loads structural and text diffs", function()
        local base = change({ "root()" }, "base", {
            ["a.lua"] = { "local x = 1", "local y = 2", "return x" },
            ["gone.txt"] = { "old" },
        })
        change({ base }, "edit", {
            ["a.lua"] = { "local x = 10", "local y = 2", "return x + y" },
            ["gone.txt"] = false,
            ["new.txt"] = { "new", "lines" },
        })

        local result = assert(diff("@"))
        assert.is_true(#result.operation > 0)
        assert.is_true(result.working_copy)
        local summary = {}
        for path, entry in pairs(files(result)) do
            summary[path] = { entry.status, entry.additions, entry.deletions }
        end
        assert.same({
            ["a.lua"] = { "changed", 2, 2 },
            ["gone.txt"] = { "deleted", 0, 1 },
            ["new.txt"] = { "created", 2, 0 },
        }, summary)

        local entry = files(result)["a.lua"]
        local file, preview
        local done = false
        local _, start_preview = entry.load(function(value)
            done, file = true, value
        end)
        start_preview(function(value) preview = value end)
        assert.is_true(vim.wait(10000, function() return done and preview ~= nil end))

        assert.equals("Lua", file.language)
        assert.same({ "local x = 1", "local y = 2", "return x" }, file.left)
        assert.same({ "local x = 10", "local y = 2", "return x + y" }, file.right)
        assert.same({ { 0, 0 }, { 1, 1 }, { 2, 2 } }, file.aligned_lines)
        assert.same({ [0] = { { start = 10, ["end"] = 11 } } }, file.removed)
        assert.same({
            [0] = { { start = 10, ["end"] = 12 } },
            [2] = { { start = 9, ["end"] = 10 }, { start = 11, ["end"] = 12 } },
        }, file.added)
        assert.equals("Text", preview.language)
        assert.same(file.right, preview.right)

        local gone = await(files(result)["gone.txt"].load)
        assert.same({ { "old" }, {} }, { gone.left, gone.right })
    end)

    it("honors explicit language overrides on newly added files", function()
        change({ "root()" }, "base", { CustomFile = { "local x = 1" } })
        local previous = vim.env.DFT_OVERRIDE
        vim.env.DFT_OVERRIDE = "CustomFile:lua"
        local ok, file = pcall(function() return await(assert(diff("@")).files[1].load) end)
        vim.env.DFT_OVERRIDE = previous
        assert(ok, file)
        assert.equals("Lua", file.language)
    end)

    it("loads literal paths and renames", function()
        local odd = 'odd "q"\\\n*.txt'
        local base = change({ "root()" }, "base", { [odd] = { "a", "b" }, ["move.txt"] = { "same" } })
        change({ base }, "edit", { [odd] = { "a", "B" } })
        os.rename(repo .. "/move.txt", repo .. "/moved.txt")
        snapshot()

        local entries = files(assert(diff("@")))
        local moved = entries["moved.txt"]
        assert.same(
            { "created", "move.txt", 0, 0 },
            { moved.status, moved.moved_from, moved.additions, moved.deletions }
        )
        local file = await(moved.load)
        assert.same({ "move.txt", {}, { "same" } }, { file.moved_from, file.left, file.right })

        file = await(entries[odd].load)
        assert.same({ { "a", "b" }, { "a", "B" } }, { file.left, file.right })
        assert.same({ [1] = { { start = 0, ["end"] = 1 } } }, file.added)
    end)

    it("loads one literal root-relative path like the listing", function()
        local odd = 'odd "q"\\\n*.txt'
        local base = change({ "root()" }, "base", {
            [odd] = { "a", "b" },
            ["a.lua"] = { "local x = 1" },
            ["kept.txt"] = { "same" },
            ["move.txt"] = { "moved" },
        })
        vim.fn.mkdir(repo .. "/sub")
        change({ base }, "edit", { [odd] = { "a", "B" }, ["a.lua"] = { "local x = 2" }, ["sub/b.txt"] = { "b" } })
        os.rename(repo .. "/move.txt", repo .. "/moved.txt")
        snapshot()

        local entries, sub = files(assert(diff("@"))), repo .. "/sub"
        for _, path in ipairs({ odd, "a.lua", "moved.txt", "sub/b.txt" }) do
            assert.same(await(entries[path].load), assert(load_file(path, sub)))
        end
        for _, path in ipairs({ "*.txt", "kept.txt", "sub", "b.txt" }) do
            local file, err = load_file(path, sub)
            assert.is_nil(file)
            assert.matches("has no changes in @", err, 1, true)
        end
    end)

    it("pins listings and loads to the listed operation", function()
        local base = change({ "root()" }, "base", { ["a.txt"] = { "one" } })
        change({ base }, "edit", { ["a.txt"] = { "two" } })

        local first = assert(diff("@"))
        assert.same({ unchanged = true }, diff("@", first.operation))
        change({ "@" }, "later", { ["a.txt"] = { "three" } })

        local file = await(first.files[1].load)
        assert.same({ { "one" }, { "two" } }, { file.left, file.right })

        local second = assert(diff("@", first.operation))
        assert.are_not.equal(first.operation, second.operation)
        file = await(second.files[1].load)
        assert.same({ { "two" }, { "three" } }, { file.left, file.right })
    end)

    it("diffs revsets with several heads and conflicted files", function()
        local base = change({ "root()" }, "base", { ["f.txt"] = { "1", "2", "3" } })
        local left = change({ base }, "left", { ["f.txt"] = { "L", "2", "3" } })
        local right = change({ base }, "right", { ["f.txt"] = { "1", "2", "R" } })

        local merged = assert(diff(left .. " | " .. right))
        assert.is_false(merged.working_copy)
        local entry = merged.files[1]
        assert.same({ 2, 2 }, { entry.additions, entry.deletions })
        local file = await(entry.load)
        assert.same({ { "1", "2", "3" }, { "L", "2", "R" } }, { file.left, file.right })

        local other = change({ base }, "other", { ["f.txt"] = { "O", "2", "3" } })
        jj("rebase", "-r", other, "--onto", left)
        entry = assert(diff(other)).files[1]
        assert.is_true(entry.conflict)
        file = await(entry.load)
        assert.same({ "L", "2", "3" }, file.left)
        assert.matches("^<<<<<<<", file.right[1])
        assert.same({ "2", "3" }, { unpack(file.right, #file.right - 1) })
    end)

    it("reports jj errors", function()
        local result, err = diff("missing")
        assert.is_nil(result)
        assert.matches("missing", err)

        vim.fn.mkdir(root .. "/plain")
        result, err = diff("@", nil, root .. "/plain")
        assert.is_nil(result)
        assert.matches("no jj repo", err, 1, true)
    end)

    it("detects working-copy endpoints and diffs live buffer text against the base", function()
        local base = change({ "root()" }, "base", { ["a.lua"] = { "local x = 1", "return x" } })
        change({ base }, "edit", { ["a.lua"] = { "local x = 2", "return x" } })

        assert.is_true(assert(diff("@")).working_copy)
        assert.is_true(assert(diff("@-..@")).working_copy)
        assert.is_false(assert(diff("@-")).working_copy)

        local entry = assert(diff("@")).files[1]
        local live = await(function(done) return entry.diff_live("local x = 99\nlocal y = 3\nreturn x + y\n", done) end)
        assert.equals("Lua", live.language)
        assert.same({ "local x = 1", "return x" }, live.left)
        assert.same({ "local x = 99", "local y = 3", "return x + y" }, live.right)
        assert.same({ { start = 10, ["end"] = 12 } }, live.added[0])
    end)

    it("diffs arbitrary from/to ranges including sibling branches, reverse diffs, and local_trunk()", function()
        local base = change({ "root()" }, "base", { ["a.txt"] = { "base" } })
        jj("bookmark", "create", "main", "-r", base)
        local left = change({ base }, "left", { ["a.txt"] = { "left" } })
        local right = change({ base }, "right", { ["a.txt"] = { "right" } })

        -- Sibling branches: left -> right (which is @)
        local sibling = assert(diff({ from = left, to = right }))
        assert.is_true(sibling.working_copy)
        local file = await(sibling.files[1].load)
        assert.same({ { "left" }, { "right" } }, { file.left, file.right })

        -- Reverse diff: @ -> base
        local reverse = assert(diff({ from = "@", to = base }))
        assert.is_false(reverse.working_copy)
        file = await(reverse.files[1].load)
        assert.same({ { "right" }, { "base" } }, { file.left, file.right })

        -- local_trunk() alias resolves local main bookmark
        local from_trunk = assert(diff({ from = ("fork_point(local_trunk()|%s)"):format(right), to = right }))
        assert.is_true(from_trunk.working_copy)
        file = await(from_trunk.files[1].load)
        assert.same({ { "base" }, { "right" } }, { file.left, file.right })
    end)
end)
