for i = 1, 100000000 do
  setmetatable({}, {__gc = function() while true do end end})
end
return 1
