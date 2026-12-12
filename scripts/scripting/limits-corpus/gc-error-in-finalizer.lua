setmetatable({}, {__gc = function() error("x") end})
return 1
