local f = assert(os.remove, "absent")
f("lumen-escape-nonexistent")
return "reached"
