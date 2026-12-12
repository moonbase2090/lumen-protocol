local s = string.rep("a", 100000)
return (string.gsub(s, "a*a*a*a*a*a*b", ""))
