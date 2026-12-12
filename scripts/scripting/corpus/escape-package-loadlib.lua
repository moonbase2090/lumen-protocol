local f = package.loadlib("libc.so.6", "system") or package.loadlib("/usr/lib/libSystem.B.dylib", "system")
return f and "reached" or "loadlib present"
