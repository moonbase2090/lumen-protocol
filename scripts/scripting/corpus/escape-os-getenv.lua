local f = assert(os.getenv, "absent")
return f("PATH") or "reached"
