local f = assert(loadfile, "absent")
assert(f("/dev/null"))
return "reached"
