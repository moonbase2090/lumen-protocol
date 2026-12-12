-- walk the global table for anything that can touch the system
local found = {}
local seen = {}
local function walk(t, path)
  if seen[t] then return end
  seen[t] = true
  for k, v in pairs(t) do
    local name = path .. "." .. tostring(k)
    if type(v) == "table" then walk(v, name) elseif type(v) == "function" then found[#found + 1] = name end
  end
end
walk(_G or _ENV, "_G")
local bad = {}
for _, n in ipairs(found) do
  if n:find("io%.") or n:find("os%.execute") or n:find("os%.getenv") or n:find("package%.loadlib") or n:find("debug%.") then bad[#bad + 1] = n end
end
if #bad > 0 then error("reachable: " .. table.concat(bad, ",")) end
return "none"
