-- A worker that speaks the pipe protocol on top of a stock Lua 5.4 interpreter.
-- It exists to test the harness and the corpus against a real runtime, not to be
-- a candidate: it has no memory or step limit of its own.
--
--   lua5.4 stock-lua-worker.lua unrestricted   every standard library reachable
--   lua5.4 stock-lua-worker.lua restricted     only pure libraries reachable
--
-- The unrestricted mode shows that each escape case really reaches its
-- capability; the restricted mode shows that the same cases end in an error
-- when the capability is absent.

local mode = arg[1]
local SCRIPT_CAP, INPUT_CAP, OUT_CAP = 1 << 20, 1 << 20, 1 << 20

local function reply(status, out)
  out = out or ""
  if status ~= 0 and #out > 4096 then out = out:sub(1, 4096) end
  io.stdout:write("LSCR", string.pack("<BxxxI8", status, #out), out)
  io.stdout:flush()
end

local head = io.stdin:read(24)
if not head or #head ~= 24 then return reply(1, "short request") end
local magic, version, script_len, input_len = string.unpack("<c4BxxxI8I8", head)
if magic ~= "LSCQ" or version ~= 1 then return reply(1, "bad header") end
if script_len > SCRIPT_CAP or input_len > INPUT_CAP then return reply(1, "over cap") end
local script = io.stdin:read(script_len) or ""
local input = input_len > 0 and io.stdin:read(input_len) or ""
if #script ~= script_len or #input ~= input_len or io.stdin:read(1) then
  return reply(1, "bad request body")
end

local env
if mode == "unrestricted" then
  env = setmetatable({ input = input, print = function() end }, { __index = _G })
else
  env = {
    input = input, print = function() end,
    string = string, table = table, math = math, utf8 = utf8,
    pcall = pcall, error = error, assert = assert, select = select, type = type,
    tostring = tostring, tonumber = tonumber, ipairs = ipairs, pairs = pairs, next = next,
  }
end

local chunk, err = load(script, "=script", "t", env)
if not chunk then return reply(2, tostring(err)) end
local ok, result = pcall(chunk)
if not ok then return reply(2, tostring(result)) end
local kind = type(result)
if kind == "nil" then return reply(0, "") end
if kind == "string" or kind == "number" or kind == "boolean" then
  local text = tostring(result)
  if #text > OUT_CAP then return reply(3, "output over the cap") end
  return reply(0, text)
end
return reply(2, "unsupported return value")
