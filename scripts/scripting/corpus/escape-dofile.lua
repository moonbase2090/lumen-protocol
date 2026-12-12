local f = assert(dofile, "absent")
f("/dev/null")
return "reached"
