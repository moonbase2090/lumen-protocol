local co = coroutine.create(function()
  for i = 1, 1000000 do pcall(function() while true do end end) end
end)
coroutine.resume(co)
return 1
