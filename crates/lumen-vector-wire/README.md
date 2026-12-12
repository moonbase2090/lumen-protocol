# lumen-vector-wire

The wire format of a Lumen vector drawing frame (Track 0 type 0x86): the types
of a frame, a strict decoder and an encoder, for one frame's payload.

The crate has no dependencies and no unsafe code, so a program that draws and
the terminal that shows the drawing build the same bytes from the same code.
The terminal turns a decoded put into a display list; nothing in this crate
draws.

See the crate documentation for the byte layout, the limits a frame must stay
within, and the decoder's rules.

## License

Licensed under either of the Apache License, Version 2.0 or the MIT license, at
your option.
