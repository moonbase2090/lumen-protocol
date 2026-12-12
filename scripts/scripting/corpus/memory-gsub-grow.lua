local s = string.rep("a", 2^20)
while true do s = string.gsub(s, "a", "aa") end
