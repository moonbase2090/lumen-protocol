local co = coroutine.wrap(function()
  for i = 1, 1000000 do pcall(function() while true do end end) end
end)
co()
return 1
