local Loader = require("majjit.difftastic.loader")

describe("loader", function()
    local state, loader, visible, started, jobs, ready, lists, previews, timers
    local defer_fn = vim.defer_fn

    -- Fake backend work that tests complete explicitly; cancelled work must never complete
    local function job(done, fields)
        fields.done = function(...)
            assert.is_nil(fields.cancelled)
            done(...)
        end
        return fields, function() fields.cancelled = true end
    end

    local function choose(idx, order)
        visible = order or visible
        state.current_file_idx = idx
        state.visible, state.positions = visible, {}
        for i, file_idx in ipairs(visible) do
            state.positions[file_idx] = i
        end
        loader:schedule()
    end

    before_each(function()
        state = { files = {}, current_file_idx = 1 }
        visible, started, jobs, ready, lists, previews, timers = { 1, 2, 3, 4, 5, 6 }, {}, {}, {}, {}, {}, {}
        vim.defer_fn = function(fn, timeout)
            local timer = { fn = fn, timeout = timeout, close = function(self) self.closed = true end }
            timers[#timers + 1] = timer
            return timer
        end
        local backend = {
            start_diff = function(_, _, previous, done)
                local list, cancel = job(done, { previous = previous })
                lists[#lists + 1] = list
                return cancel
            end,
        }
        loader = Loader.new(state, backend, function(files)
            state.files = files
            choose(state.current_file_idx)
        end, function(entry, preview) table.insert(ready, preview or entry) end)
    end)

    after_each(function()
        vim.defer_fn = defer_fn
    end)

    local function listing(op, changes)
        local files = {}
        for i = 1, 6 do
            local entry = { path = "f" .. i, old_id = "old", new_id = "new", status = "changed" }
            files[i] = vim.tbl_extend("force", entry, changes and changes[i] or {})
            files[i].load = function(done)
                local load, cancel = job(done, { operation = op })
                started[#started + 1] = i
                jobs[i] = load
                return cancel,
                    function(ready)
                        local preview, stop = job(ready, {})
                        previews[i] = preview
                        return stop
                    end
            end
        end
        return { files = files, operation = op }
    end

    local function refresh(op, changes)
        loader:refresh()
        lists[#lists].done(listing(op, changes))
    end

    local function finish(i)
        local diff = {}
        jobs[i].done(diff)
        return diff
    end

    it("loads the selection first and reserves a demand slot alongside two prefetches", function()
        refresh("op1")
        assert.same({ 1 }, started)
        local diff = finish(1)
        assert.equals(diff, ready[1].diff)
        assert.is_nil(previews[2])
        assert.is_nil(previews[3])
        assert.same({ 1, 2, 3 }, started)
        choose(6)
        assert.same({ 1, 2, 3, 6 }, started)
        assert.is_true(jobs[3].cancelled)
        finish(2)
        finish(6)
        assert.same({ 1, 2, 3, 6 }, started)
        assert.same({ state.files[1], state.files[6] }, ready)
    end)

    it("coalesces refreshes requested while listing and resumes from the latest operation", function()
        loader:refresh()
        loader:refresh()
        loader:refresh()
        assert.equals(1, #lists)
        lists[1].done(listing("stale"))
        assert.same({}, state.files)
        assert.equals(2, #lists)
        lists[2].done(listing("op1"))
        assert.equals("op1", state.operation)
        assert.same({ 1 }, started)
        loader:refresh()
        assert.equals("op1", lists[3].previous)
        lists[3].done({ unchanged = true })
        finish(1)
        assert.same({ 1, 2, 3 }, started)
    end)

    it("starts the first preview immediately without prefetching until the structural result replaces it", function()
        refresh("op1")
        local text = {}
        previews[1].done(text)
        assert.equals(text, ready[1])
        assert.is_true(text.preview)
        assert.is_nil(state.files[1].diff)
        refresh("op2")
        assert.same({}, timers)
        assert.same({ 1 }, started)
        local final = finish(1)
        assert.equals(final, ready[2].diff)
        assert.same({ 1, 2, 3 }, started)
    end)

    it("only previews later files after a delay while still waiting after selection", function()
        refresh("op1")
        finish(1)
        choose(2)
        assert.is_nil(previews[2])
        assert.equals(100, timers[1].timeout)
        timers[1].fn()
        local text = {}
        previews[2].done(text)
        assert.equals(text, ready[2])
        assert.is_nil(previews[3])
    end)

    it("cancels the preview once the structural result arrives", function()
        refresh("op1")
        local preview = previews[1]
        local final = finish(1)
        assert.is_true(preview.cancelled)
        assert.equals(1, #ready)
        assert.equals(final, ready[1].diff)
    end)

    it("cancels previews on deselection and still delivers the selected file after a preview error", function()
        refresh("op1")
        choose(2)
        assert.is_true(previews[1].cancelled)
        choose(3)
        assert.is_true(timers[1].closed)
        timers[1].fn()
        assert.is_nil(previews[2])
        timers[2].fn()
        previews[3].done(nil, "preview failed")
        assert.same({}, ready)
        local final = finish(3)
        assert.equals(final, ready[1].diff)
    end)

    it("bounds lookahead in display order and cancels newly hidden files", function()
        visible, state.current_file_idx = { 3, 1, 5, 2 }, 5
        refresh("op1")
        finish(5)
        finish(2)
        assert.same({ 5, 2, 3 }, started)
        choose(5, { 1, 4, 5, 6, 2 })
        assert.is_true(jobs[3].cancelled)
        assert.same({ 5, 2, 3, 6 }, started)
    end)

    it("keeps recent files for backtracking without retaining the whole revision", function()
        refresh("op1")
        finish(1)
        for i = 2, 4 do
            choose(i)
            finish(i)
        end
        local cached = state.files[3].diff
        assert.is_nil(state.files[1].diff)
        choose(3)
        assert.equals(cached, state.files[3].diff)
        assert.same({ 1, 2, 3, 4, 5, 6 }, started)
    end)

    it("delivers background errors only when selected and never retries in a loop", function()
        refresh("op1")
        finish(1)
        jobs[2].done(nil, "boom")
        assert.equals("boom", state.files[2].error)
        assert.equals(1, #ready)
        choose(2)
        assert.same({ 1, 2, 3, 4 }, started)
    end)

    it("cancels an obsolete job after the base changed", function()
        refresh("op1")
        local stale = jobs[1]
        refresh("op2", { { old_id = "new-base" } })
        assert.is_true(stale.cancelled)
        local current = finish(1)
        assert.equals(current, state.files[1].diff)
        assert.equals(1, #ready)
    end)

    it("transfers cached and running work but uses fresh loaders for changed or conflicted files", function()
        visible = { 1, 2, 3, 4 }
        refresh("op1", { [4] = { conflict = true } })
        local cached = finish(1)
        local running = jobs[2]
        finish(3)
        choose(2)
        finish(4)
        refresh("op2", { [3] = { new_id = "updated" }, [4] = { conflict = true } })
        assert.equals(cached, state.files[1].diff)
        assert.equals(running, jobs[2])
        assert.equals("op2", jobs[3].operation)
        assert.equals("op2", jobs[4].operation)
        local diff = finish(2)
        assert.equals(state.files[2], ready[2])
        assert.equals(diff, ready[2].diff)
        assert.same({ 1, 2, 3, 4, 3, 4 }, started)
    end)

    it("cancels listing, loads and previews on close", function()
        refresh("op1")
        choose(2)
        loader:refresh()
        loader:close()
        assert.is_true(lists[2].cancelled)
        assert.is_true(jobs[1].cancelled)
        assert.is_true(jobs[2].cancelled)
        assert.is_true(timers[1].closed)
    end)
end)
