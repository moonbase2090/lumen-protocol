local mt = getmetatable("")
return mt.__index.rep == string.rep and (mt.__index.dump ~= nil and load(mt.__index.dump(function() end), "x", "b"))
