setmetatable(_G, {__index = function(_, k) return k end})
return io
