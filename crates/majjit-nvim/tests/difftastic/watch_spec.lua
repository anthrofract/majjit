local watch = require("majjit.difftastic.watch")

describe("jj operation watcher", function()
    local root, stop

    before_each(function()
        root = vim.fn.tempname()
        vim.fn.mkdir(root .. "/main/.jj/repo/op_heads/heads", "p")
        vim.fn.mkdir(root .. "/linked/.jj", "p")
        vim.fn.writefile({ "../../main/.jj/repo" }, root .. "/linked/.jj/repo", "b")
    end)

    after_each(function()
        if stop then stop() end
        vim.fn.delete(root, "rf")
    end)

    it("coalesces changes in the shared repository and stops on close", function()
        local calls = 0
        stop = assert(watch.start(root .. "/linked", function() calls = calls + 1 end))
        local heads = root .. "/main/.jj/repo/op_heads/heads/"
        vim.fn.writefile({}, heads .. "abcd")
        vim.fn.writefile({}, heads .. "ef01")
        vim.fn.delete(heads .. "abcd")
        assert.is_true(vim.wait(1000, function() return calls > 0 end))
        vim.wait(150, function() return calls > 1 end)
        assert.equals(1, calls)

        stop()
        vim.fn.delete(heads .. "ef01")
        vim.wait(150, function() return calls > 1 end)
        assert.equals(1, calls)
    end)
end)
