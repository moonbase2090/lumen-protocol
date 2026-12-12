local n = 0
local function spin() while true do n = n + 1 end end
for i = 1, 200000 do pcall(spin) end
return n
