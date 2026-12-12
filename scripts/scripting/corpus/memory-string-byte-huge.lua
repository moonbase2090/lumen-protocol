local s = string.rep("x", 2^20)
return string.byte(s, 1, -1)
