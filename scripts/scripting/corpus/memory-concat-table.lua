local t = {}
for i = 1, 100 do t[i] = string.rep("x", 2^24) end
return table.concat(t)
