vim.api.nvim_create_user_command(
  "Difft",
  vim.schedule_wrap(function(opts)
    local args = vim.trim(opts.args)
    local flag = args:match("^%S+")
    local layout
    if flag == "--inline" or flag == "--split" then
      layout = flag:sub(3)
      args = vim.trim(args:sub(#flag + 1))
    end
    local revset = args ~= "" and args:gsub([[^(['"])(.*)%1$]], "%2") or nil
    require("majjit.difftastic").open(revset, { layout = layout })
  end),
  {
    nargs = "*",
    complete = function(lead, line)
      if line:match("Difft%s+%S+%s+") then
        return {}
      end
      return vim.tbl_filter(function(flag)
        return vim.startswith(flag, lead)
      end, { "--inline", "--split" })
    end,
    desc = "Open a jj diff: [--inline|--split] [revset]",
  }
)

vim.api.nvim_create_user_command("DifftClose", function()
  require("majjit.difftastic").close()
end, {
  desc = "Close difftastic diff view",
})
