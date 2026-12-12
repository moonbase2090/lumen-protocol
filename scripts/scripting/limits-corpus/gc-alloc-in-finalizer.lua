setmetatable({}, {__gc = function()
  local t = {}
  for i = 1, 100000000 do t[i] = i end
end})
return 1
