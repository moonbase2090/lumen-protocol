local f, err = load(string.dump(function() return "reached" end), "x", "b")
if not f then error(err) end
return f()
