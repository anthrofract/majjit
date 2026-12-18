vim.opt.swapfile = false
vim.env.JJ_CONFIG = ""
vim.env.JJ_USER = "Test"
vim.env.JJ_EMAIL = "test@example.org"

require("plenary.busted").run(arg[1])
