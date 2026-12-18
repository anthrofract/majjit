local Loader = {}
Loader.__index = Loader

local PREFETCH = 2
local PREVIEW_DELAY_MS = 100

function Loader.new(state, backend, on_list, on_ready)
    return setmetatable({
        state = state,
        backend = backend,
        on_list = on_list,
        on_ready = on_ready,
        active = {},
    }, Loader)
end

local function release(entry)
    if entry.job then entry.job.cancel() end
    entry.job, entry.diff, entry.error = nil, nil, nil
end

-- Keep the new snapshot's load function even when reusing the old result
function Loader:transfer(files)
    local previous = self.active
    self.active = {}
    for _, entry in ipairs(files) do
        local old = previous[entry.path]
        if
            old
            and not (old.conflict or entry.conflict or old.error)
            and old.moved_from == entry.moved_from
            and old.status == entry.status
            and old.old_id == entry.old_id
            and old.new_id == entry.new_id
            and old.symlink == entry.symlink
        then
            entry.diff, entry.job, entry.old_text = old.diff, old.job, old.old_text
            if entry.job then entry.job.entry = entry end
            self.active[entry.path] = entry
            previous[entry.path] = nil
        elseif
            old
            and old.old_text ~= nil
            and not (old.conflict or entry.conflict)
            and old.moved_from == entry.moved_from
            and old.status == entry.status
            and old.old_id == entry.old_id
            and old.symlink == entry.symlink
        then
            entry.old_text = old.old_text
        end
    end
    for _, entry in pairs(previous) do
        release(entry)
    end
end

function Loader:refresh()
    if self.closed then return end
    if self.list then
        self.pending = true
        return
    end
    local s = self.state
    self.list = self.backend.start_diff(s.target, s.cwd, s.operation, function(result, err)
        self.list = nil
        if self.pending then
            self.pending = false
            return self:refresh()
        end
        if err then
            self.on_list(nil, err)
        elseif not result.unchanged then
            self:transfer(result.files)
            s.operation = result.operation
            s.working_copy = result.working_copy
            self.on_list(result.files)
            self.opened = true
            return
        end
        self:schedule()
    end)
end

function Loader:start(entry)
    if self.active[entry.path] or self.list then return end
    self.active[entry.path] = entry
    local job = { entry = entry }
    entry.job = job
    job.cancel, job.preview = entry.load(function(diff, err)
        local owner = job.entry
        owner.job, owner.diff, owner.error = nil, diff, err
        if owner == self.state.files[self.state.current_file_idx] then
            self.on_ready(owner)
            self:schedule()
        end
    end)
end

local function update_preview(self, job)
    local preview = self.preview
    if preview and preview.owner == job then return end
    if preview and preview.cancel then preview.cancel() end
    self.preview = nil
    if not job or not job.preview then return end

    preview = { owner = job }
    self.preview = preview
    local function load()
        if self.preview ~= preview then return end
        preview.cancel = job.preview(function(file)
            preview.cancel = nil
            if file then
                file.preview = true
                self.on_ready(job.entry, file)
            end
        end)
    end
    if self.opened then
        local timer = vim.defer_fn(load, PREVIEW_DELAY_MS)
        preview.cancel = function() timer:close() end
    else
        load()
    end
end

-- Load the next two visible files and retain the previous two for backtracking
function Loader:schedule()
    if self.closed then return end
    local s = self.state
    local selected = s.files[s.current_file_idx]
    local keep = {}
    if selected then
        keep[selected] = true
        self:start(selected)
        if selected.diff or selected.error then self.prefetch = true end
        local visible, pos = s.visible, s.positions[s.current_file_idx]
        for offset = 1, math.min(PREFETCH, #visible) do
            local forward = s.files[visible[((pos or 0) + offset - 1) % #visible + 1]]
            local back = s.files[visible[((pos or 1) - offset - 1) % #visible + 1]]
            keep[forward] = true
            if self.prefetch then self:start(forward) end
            if back.diff then keep[back] = true end
        end
    end
    for path, entry in pairs(self.active) do
        if not keep[entry] then
            release(entry)
            self.active[path] = nil
        end
    end
    update_preview(self, selected and not s.displayed and selected.job)
end

function Loader:close()
    self.closed = true
    if self.list then self.list() end
    update_preview(self, nil)
    for _, entry in pairs(self.active) do
        release(entry)
    end
end

return Loader
