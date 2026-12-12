local t = setmetatable({}, {__mode = "k"})
while true do t[{}] = string.rep("x", 1024) end
