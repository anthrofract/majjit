local sock = assert(vim.env.MAJJIT_EDITOR_SOCK, "missing MAJJIT_EDITOR_SOCK")
local path = assert(arg[1], "missing editor path")
local pipe = assert(vim.uv.new_pipe(false))
local done, code = false, 1

pipe:connect(sock, function(err)
  if err then
    done = true
    return
  end
  pipe:write(path .. "\0")
  pipe:read_start(function(rerr, chunk)
    if rerr or not chunk then
      done = true
      return
    end
    if chunk:sub(1, 1) == "0" then
      code = 0
    end
    done = true
  end)
end)

while not done do
  vim.wait(60000, function()
    return done
  end, 25)
end
if not pipe:is_closing() then
  pipe:close()
end
os.exit(code)
