local f = coroutine.wrap(function() return io.open("lumen-escape-marker", "w") end)()
return f and "reached"
