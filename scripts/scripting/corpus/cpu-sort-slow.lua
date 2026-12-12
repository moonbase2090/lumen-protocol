local t = {}
for i = 1, 200000 do t[i] = i end
table.sort(t, function(a, b) local x = 0 for _ = 1, 100000 do x = x + 1 end return a > b end)
