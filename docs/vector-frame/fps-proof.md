# The 60 frames a second proof

Whether a vector drawing replaced every frame holds 60 frames a second in Bright,
measured from real output, and a guard that fails loudly when it stops holding.

## What is measured

A sender (`vector_fps_send`) puts one gradient chart at a fixed id every 1/60 s,
using the real wire encoder, from the alternate screen at a grid place. Bright's
frame log (`LUMEN_FRAME_LOG`) records every redraw: when it began, the milliseconds
spent drawing, converting and presenting, and `drawing_seq`, the number of the put whose
picture the first live drawing is showing on that redraw. That is what is on the
screen, not what has been accepted: while a replacement is still drawn in bands on the
worker it stays at the old put (`Table::first_shown_puts`; `first_puts` counts accepted
puts). The sender's chart is small and is drawn at once, so the two agree for it, which
the pipeline test asserts. The verdict (`vector_fps_verdict`) joins
the sender's log with that file.

The 16-bit put number is also drawn into the picture as black and white squares along
the bottom, so a screen capture can be read back frame by frame.

## The bars, each with its reason

| bar | value | why |
|-----|-------|-----|
| offered rate | at least 59 puts/s | below that the run does not test 60 Hz |
| refused puts | 0 | admission limits stay in force; a refused drawing is a finding |
| redraw p95 | at most 16.67 ms | a redraw (draw, convert, present) must fit one frame 19 times in 20 |
| redraw worst | at most 33.3 ms | one redraw taking two frames is a visible hitch |
| stutters | at most 1% of gaps over 25 ms | one in a hundred is once every 1.7 s |
| dropped frames | at most 1% | a put applied but never shown |
| held frames | at most 1% | a put shown for more than a frame and a half before the next one: the eye sees a repeat. Extra redraws of the same put are reported, not judged: they cost time but change nothing on screen |
| puts never applied | at most 1% plus 3 | the counter stayed behind the sender; 3 may be in flight when the logs stop |
| largest payload | 64 KiB | the frame budget |
| puts in the busiest second | at most 120 | the per-drawing put rate |
| bytes in the busiest second | at most 8 MiB | the producer's byte allowance |

A bar that cannot be judged (no redraws, no `drawing_seq` column, no put shown) fails.
The report prints one line per bar and `PASS` or `FAIL`; the exit status is 0, 1, or 2
for a log that cannot be read.

## Running it

Everything lives in `crates/lumen-vector` (tests and examples), so it adds no
dependency.

* Unit tests: `cargo test -p lumen-vector --test vector_fps_verdict --test vector_fps_sender`
  build a log for each bar on its own and check the sender's frames decode and carry
  their number.
* CI-sized pipeline: `cargo test -p lumen-term --features window --test vector_fps_pipeline`
  feeds real sender frames through a pty, the shipped layer and the drawing table and
  checks every put was applied in order. It judges only what does not depend on the
  machine's speed (`judge_structure`).
* In-process proof, no window:
  `cargo build --release -p lumen-vector --example vector_fps_send --example vector_fps_verdict`
  then
  `cargo run --release -p lumen-term --features window --example vector_fps_inproc -- target/release/examples/vector_fps_send 30 send.csv frames.csv`
  and `target/release/examples/vector_fps_verdict send.csv frames.csv`. It leaves out
  handing the buffer to the display system (`present_ms` is 0).
* The window, in a clean VM: `scripts/vector-fps-vm.sh` (see below). This is the proof;
  the in-process run is a guide while developing and is not a measurement of Bright.

## The clean-VM capture

Proofs run only in a throwaway macOS VM: clone, run, delete. At most two macOS VMs run
at once on the build host, so the script refuses to start a third. It builds in release
with the shipped features, copies the binaries in, starts `lumen-term` in the VM's GUI
session with `LUMEN_FRAME_LOG` set and the sender as its program, copies the two logs
out, runs the verdict, and stops and deletes the clone.

The script has run many times; every run's logs and verdict inputs are kept under
`docs/proof/vector-fps-60/`, and `scripts/vector-fps-record.sh` recomputes each run's
verdict from them, so the table in `docs/proof/vector-fps-60.txt` can be checked without
a VM. Before a run the script waits for the host's one and five minute load to fall
under `HOST_LOAD_MAX` (6) and records whether it did; `WARM` (5 s) delays the sender
after the window starts, and `SETTLE` (120 s) is the wait after the clone logs in.
