local f = assert(os.rename, "absent")
f("lumen-escape-nonexistent", "lumen-escape-other")
return "reached"
