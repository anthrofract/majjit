local process = require("majjit.difftastic.processor").process
local entry = { path = "file.lua" }

describe("diff processing", function()
    it("keeps additions and deletions when an existing file crosses zero lines", function()
        local added = process(entry, '[{"path":"file.lua","status":"created"}]', "", "one\r\n\r\n")
        assert.same({ "one", "" }, added.right)
        assert.same({ { nil, 0 }, { nil, 1 } }, added.aligned_lines)
        local deleted = process(entry, '[{"path":"file.lua","status":"deleted"}]', "one", "")
        assert.same({ { 0 } }, deleted.aligned_lines)
    end)

    it("keeps context around changes omitted from the structural diff", function()
        local file = process(entry, "[]", "a\nb\nc\n", "x\na\nc\ny\n")
        assert.same({ { nil, 0 }, { 0, 1 }, { 1 }, { 2, 2 }, { nil, 3 } }, file.aligned_lines)
    end)

    it("distinguishes a mode change from a binary file and an empty file", function()
        assert.same({ { 0, 0 } }, process(entry, nil, "same", "same").aligned_lines)
        assert.matches("Binary", process(entry, nil, "", "x\0y").message)
        assert.matches("Binary", process(entry, '[{"path":"file.lua","language":"Binary"}]', "old", "new").message)
        local empty = process(entry, nil, "", "")
        assert.is_nil(empty.message)
        assert.same({}, empty.aligned_lines)
    end)

    it("uses source lines when decoded highlights would exceed the raw text", function()
        local json = [=[[
            {"path":"file.lua","aligned_lines":[[0,0],[1,1]],"chunks":[[
                {"rhs":{"line_number":0,"changes":[{"start":4,"end":5,"content":"2"}]}}
            ]]}
        ]]=]
        local file = process(entry, json, "\233=1", "\233=2")
        assert.same({ { 0 }, { nil, 0 } }, file.aligned_lines)
        assert.same({}, file.added)
    end)

    it("merges overlapping and touching spans without swallowing unchanged bytes", function()
        local json = [=[[
            {"path":"file.lua","aligned_lines":[[0,0]],"chunks":[[
                {"rhs":{"line_number":0,"changes":[
                    {"start":7,"end":9},{"start":1,"end":4},{"start":0,"end":2},{"start":4,"end":5}
                ]}}
            ]]}
        ]]=]
        local file = process(entry, json, "old", "abcde  xy")
        assert.same({ { start = 0, ["end"] = 5 }, { start = 7, ["end"] = 9 } }, file.added[0])
    end)

    it("accepts a single JSON object from direct difftastic invocation", function()
        local json = [=[{"path":"file.lua","language":"Lua","aligned_lines":[[0,0]],"chunks":[[
            {"rhs":{"line_number":0,"changes":[{"start":4,"end":5}]}}
        ]]}]=]
        local file = process(entry, json, "x = 1\n", "x = 2\n")
        assert.equals("Lua", file.language)
        assert.same({ { 0, 0 } }, file.aligned_lines)
        assert.same({ { start = 4, ["end"] = 5 } }, file.added[0])
    end)

    it("re-diffs multiline string hunks so unchanged lines become context", function()
        local old = table.concat({
            "extraConfigLua = ''",
            "  require('fzf-lua')",
            "",
            "  package.preload.majjit = function()",
            "    local ext = 'so'",
            "  end",
            "'';",
        }, "\n") .. "\n"
        local new = table.concat({
            "extraConfigLua = ''",
            "  require('fzf-lua')",
            "",
            "  vim.opt.rtp:append('majjit')",
            "  package.preload.majjit = function()",
            "    local ext = 'so'",
            "  end",
            "'';",
        }, "\n") .. "\n"
        local json = [=[{"path":"file.nix","language":"Nix",
            "aligned_lines":[[0,0],[1,1],[2,2],[3,3],[null,4],[4,5],[5,6],[6,7]],
            "chunks":[[
                {"lhs":{"line_number":0,"changes":[{"start":17,"end":19,"highlight":"string"}]},
                 "rhs":{"line_number":0,"changes":[{"start":17,"end":19,"highlight":"string"}]}},
                {"lhs":{"line_number":1,"changes":[{"start":0,"end":20,"highlight":"string"}]},
                 "rhs":{"line_number":1,"changes":[{"start":0,"end":20,"highlight":"string"}]}},
                {"lhs":{"line_number":2,"changes":[{"start":0,"end":0,"highlight":"string"}]},
                 "rhs":{"line_number":2,"changes":[{"start":0,"end":0,"highlight":"string"}]}},
                {"lhs":{"line_number":3,"changes":[{"start":0,"end":37,"highlight":"string"}]},
                 "rhs":{"line_number":3,"changes":[{"start":0,"end":30,"highlight":"string"}]}},
                {"rhs":{"line_number":4,"changes":[{"start":0,"end":37,"highlight":"string"}]}},
                {"lhs":{"line_number":4,"changes":[{"start":0,"end":20,"highlight":"string"}]},
                 "rhs":{"line_number":5,"changes":[{"start":0,"end":20,"highlight":"string"}]}},
                {"lhs":{"line_number":5,"changes":[{"start":0,"end":5,"highlight":"string"}]},
                 "rhs":{"line_number":6,"changes":[{"start":0,"end":5,"highlight":"string"}]}},
                {"lhs":{"line_number":6,"changes":[{"start":0,"end":2,"highlight":"string"}]},
                 "rhs":{"line_number":7,"changes":[{"start":0,"end":2,"highlight":"string"}]}}
            ]]}]=]

        local file = process({ path = "file.nix" }, json, old, new)
        assert.same(
            { { 0, 0 }, { 1, 1 }, { 2, 2 }, { nil, 3 }, { 3, 4 }, { 4, 5 }, { 5, 6 }, { 6, 7 } },
            file.aligned_lines
        )
        assert.same({}, file.removed)
        assert.same({}, file.added)
    end)

    it("keeps word-diffable spans on modified lines inside multiline comments and preserves non-atom lines", function()
        local old = "x = 1\n/*\nkeep\nold line\n*/\n"
        local new = "y = 1\n/*\nkeep\nnew line\n*/\n"
        local json = [=[{"path":"file.c","language":"C",
            "aligned_lines":[[0,0],[1,1],[2,2],[3,3],[4,4]],
            "chunks":[[
                {"lhs":{"line_number":0,"changes":[{"start":0,"end":1,"highlight":"normal"}]},
                 "rhs":{"line_number":0,"changes":[{"start":0,"end":1,"highlight":"normal"}]}},
                {"lhs":{"line_number":1,"changes":[{"start":0,"end":2,"highlight":"comment"}]},
                 "rhs":{"line_number":1,"changes":[{"start":0,"end":2,"highlight":"comment"}]}},
                {"lhs":{"line_number":2,"changes":[{"start":0,"end":4,"highlight":"comment"}]},
                 "rhs":{"line_number":2,"changes":[{"start":0,"end":4,"highlight":"comment"}]}},
                {"lhs":{"line_number":3,"changes":[{"start":0,"end":8,"highlight":"comment"}]},
                 "rhs":{"line_number":3,"changes":[{"start":0,"end":8,"highlight":"comment"}]}},
                {"lhs":{"line_number":4,"changes":[{"start":0,"end":2,"highlight":"comment"}]},
                 "rhs":{"line_number":4,"changes":[{"start":0,"end":2,"highlight":"comment"}]}}
            ]]}]=]

        local file = process({ path = "file.c" }, json, old, new)
        assert.same({ { 0, 0 }, { 1, 1 }, { 2, 2 }, { 3, 3 }, { 4, 4 } }, file.aligned_lines)
        -- Non-atom line 0 keeps exact difftastic span; unchanged comment lines 1, 2, 4 become context
        assert.same({ [0] = { { start = 0, ["end"] = 1 } }, [3] = { { start = 0, ["end"] = 8 } } }, file.removed)
        assert.same({ [0] = { { start = 0, ["end"] = 1 } }, [3] = { { start = 0, ["end"] = 8 } } }, file.added)
    end)

    it("preserves exact spans for single-line string edits", function()
        local json = [=[{"path":"file.lua","language":"Lua",
            "aligned_lines":[[0,0]],
            "chunks":[[
                {"lhs":{"line_number":0,"changes":[{"start":10,"end":15,"highlight":"string"}]},
                 "rhs":{"line_number":0,"changes":[{"start":10,"end":15,"highlight":"string"}]}}
            ]]}]=]
        local file = process(entry, json, 'local s = "old"\n', 'local s = "new"\n')
        assert.same({ [0] = { { start = 10, ["end"] = 15 } } }, file.removed)
        assert.same({ [0] = { { start = 10, ["end"] = 15 } } }, file.added)
    end)
end)
