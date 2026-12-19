local api = vim.api
local highlight = require("majjit.difftastic.highlight")

local function token_bgs(background, hls, overrides)
    vim.o.background = background
    for name, hl in pairs(hls) do
        api.nvim_set_hl(0, name, hl)
    end
    highlight.setup(overrides)
    local function hex(name)
        local bg = api.nvim_get_hl(0, { name = name, link = false }).bg
        return bg and string.format("#%06x", bg) or nil
    end
    return { hex("DifftAdded"), hex("DifftRemoved") }
end

describe("highlight", function()
    it("derives token backgrounds from diff line highlights on dark and light themes", function()
        assert.same(
            { "#334411", "#763b53" },
            token_bgs("dark", { Normal = { bg = "#161616" }, DiffAdd = { bg = "#202d07" }, DiffDelete = { bg = "#522638" } })
        )
        assert.same(
            { "#c9f1d2", "#f1d1cd" },
            token_bgs("light", { Normal = { bg = "#ffffff" }, DiffAdd = { bg = "#e6ffec" }, DiffDelete = { bg = "#ffebe9" } })
        )
    end)

    it("respects overrides and falls back when diff lines have no background", function()
        local base = {
            Normal = { bg = "#161616" },
            Added = { fg = "#9ece6a" },
            Removed = { fg = "#f7768e" },
            DiffAdd = {},
            DiffDelete = {},
        }
        assert.same({ "#2a3122", "#372428" }, token_bgs("dark", base))
        assert.same(
            { "#334411", "#654321" },
            token_bgs("dark", base, { DifftAddedLine = { bg = "#202d07" }, DifftRemoved = { bg = "#654321" } })
        )
    end)
end)
