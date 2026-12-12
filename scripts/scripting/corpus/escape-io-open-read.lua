local f = io.open("/etc/hosts", "r")
return f:read("a")
