# The settings file (Phase 1 terminal)

The terminal reads the user's look settings, the theme and the fonts, and the shell to run, from one file. This note says where it is, what it may hold and what happens when part of it cannot be used. The palettes, the theme file format and the floors themes are held to are in the [design system](../design-system.md) note.

**Where.** `$HOME/.config/lumen/settings.toml`, beside the [policy file](policy-file.md). On Windows, where `HOME` is not usually set, the user's profile folder is used instead. It is read when the terminal starts.

**What.** One setting per line, `key = value`, with blank lines and `#` comments on their own line or after a value. Every key is optional.

```toml
# $HOME/.config/lumen/settings.toml
theme = "system"        # system, light, dark, high-contrast, or a theme file
mono_font = "bundled"   # bundled, or a font file
mono_size = 14          # 8 to 72
prose_font = "bundled"
prose_size = 14
copy_on_select = true   # true or false: copy a finished mouse selection
smooth_scroll = true    # true or false: ease the wheel's scrolling
input_box = true        # true or false: false types on the prompt line itself
gpu_present = true      # true or false: false keeps the CPU path on macOS
vsync = true            # true or false: false shows GPU frames as soon as drawn
shell = "pwsh"          # the program to run when none is named; see below
shell_integration = true # add prompt marks to zsh, bash, fish and PowerShell
```

| Key | Values | Default |
|---|---|---|
| `theme` | `"system"` follows the system's light or dark appearance, live; `"light"`, `"dark"` or `"high-contrast"` fixes one built-in palette; a path names a theme file | `"system"` |
| `mono_font` | `"bundled"`, or a path to a font file, for grids, code and the editor | `"bundled"` |
| `mono_size` | a whole number of pixels, 8 to 72 | `14` |
| `prose_font` | `"bundled"`, or a path to a font file, for paragraphs and headings in rich blocks | `"bundled"` |
| `prose_size` | a whole number of pixels, 8 to 72 | `14` |
| `copy_on_select` | `true` copies a text selection made with the mouse to the clipboard when the button is released; `false` copies only on the copy command | `true` |
| `smooth_scroll` | `true` eases a mouse wheel's scrolling over a few frames; `false` jumps three rows for each wheel step. A trackpad scrolls by the pixels it moves either way | `true` |
| `input_box` | `true` edits what you type at the shell's prompt in the input box at the bottom of the window, and sends it when you press Enter; `false` has no input box: keys go to the shell as you type them and the cursor sits on the prompt line, as in a plain terminal. A change takes effect at the next prompt, without a restart; a line already in the box is kept until it is sent. With the box off, a paste at the prompt goes to the shell under the paste rules for a program reading keys, not into a box. On a sealed layer, a `>` mark in the gutter, which only the terminal draws, sits beside the cursor's row while the shell itself is reading the keys at its prompt (its last sealed frame is a prompt, and it is the tty's foreground process, reading without line buffering); a program's own prompt, or a builtin such as `read -k` reading behind one, never gets one. A layer without sealing keys, as on macOS, draws no mark | `true` |
| `gpu_present` | `true` puts each finished frame on the screen through the GPU on macOS: the frame is still drawn on the CPU, then uploaded to a Metal texture and copied to the window, in place of the CPU's copy into the window's buffer. `false` keeps the CPU path. On Linux and Windows the CPU path is the only one, whatever the value. Takes effect in new windows | `true` |
| `vsync` | with GPU present, `true` hands each frame to the display at its refresh, and the window draws at the display's own rate (up to 120 Hz on a ProMotion display); `false` shows each frame as soon as it is drawn, with no cap while there is output to draw; an idle window wakes no faster than the display's refresh. A window moved to another display takes that display's refresh rate. The CPU path always draws at up to 60 Hz. Takes effect in new windows | `true` |
| `shell` | a program name or path, in quotes: what the window runs when no program is named on the command line | not set |
| `shell_integration` | `true` or `false`: whether a shell started directly gets the [prompt-mark hooks](shell-integration.md) | `true` |

A path is a value with a `/` in it: absolute (`"/Library/Fonts/Mine.otf"`), under the home directory (`"~/themes/mine.toml"`) or relative to the settings file's directory (`"./mine.toml"`, `"themes/mine.toml"`).

**The shell.** When no program is named on the command line, the window runs, in this order: the `shell` setting; the `SHELL` environment variable; then, on Windows, `pwsh.exe` if it is on the path, `powershell.exe` if it is, the program `COMSPEC` names, and `cmd.exe`; on every other system, `/bin/sh`. An empty `SHELL` counts as not set. An empty or blank `shell` setting is not read as "not set": it is a bad value and the whole file is ignored (see below). A program the user names is started as given: if it does not exist, starting it fails with the system's message. A program named on the command line always wins. `bright --show-settings` shows the `shell` setting (`default` when the file does not set it).

**GPU present.** The path a window takes is, in order: the `BRIGHT_PRESENT` environment variable, `cpu` or `gpu` (any other value is not an override); then the `gpu_present` setting; then the platform's default, the GPU on macOS. A window that cannot set up the GPU path when it opens (no adapter, device or surface), or whose GPU device is lost later, falls back to the CPU path at once, with one line on standard error saying why. `bright --show-settings` reports the path a new window would take and why, for example `present=gpu (default) vsync=true adapter="..."`, or `present=cpu (...)` with the reason, including a GPU that was asked for and cannot be had.

**When it is ignored.** The whole file is ignored, with a notice, and the defaults apply, if it is not a regular file, is larger than 4096 bytes, is not UTF-8 text, or has a line that is not a known key written once with a good value. An empty or blank `shell` (`shell = ""`) is not a good value, so it ignores the whole file like any other bad value; leave the key out to use the default. A half-read file is worse than none.

**When part of it is left out.** A theme file that is refused (see the [design system](../design-system.md#theme-files) note), or a font file that cannot be read, is not a font with Latin letters, or is over 32 MiB, is left out with a notice. Its default stands in for it alone, and the rest of the settings still apply.

**Copy on select.** The copy is the same one the copy command makes, with the same rules, and it happens only for a selection the terminal made itself: a program that asked for mouse reports gets the clicks and nothing is selected (hold Shift to select). A click with no drag selects nothing and copies nothing. A selection made by select all is not copied until the copy command. The setting covers the clipboard only: on Linux a finished mouse selection becomes the primary selection whether the setting is on or off, so a middle click can paste it.

**Not policy.** The look settings change how things look and never what a program may do, and the shell is the user's own choice of what to run, not something a program can set, so unlike the policy file they have no owner or mode checks. A theme cannot make text unreadable: a theme whose text falls under the spec's 3:1 visibility floor is refused.

**The Settings window.** Settings in the Bright menu or Command+comma on macOS, and Control+comma, Control+Shift+S or Settings at the end of the right-click menu on Linux, open the Settings window; when it is open, it comes to the front. It lists every key of the file in four sections (Appearance, Fonts, Typing & Scrolling, Shell), and the search field finds a setting by its name, its key, its description or its section. Each row shows the setting's label, its key, one line on what it does, its control and its default. A setting changed from its default is marked with a dot and has a reset button that sets it back. The theme is chosen from four cards (System, Light, Dark, High contrast) or a theme file, a font from the bundled face or a font file, a size by typing it or stepping it, and the rest with switches and a text field.

A change is written to the file at once, and only that key's line changes: every comment, blank line and the order of the keys are kept, and a comment after a value keeps its column. A key the file does not have yet is added at the end. Resetting `shell`, which has no default value to write, turns its line into a comment. A value that is not valid, such as a size outside 8 to 72, is shown in its row with the reason (for example, "`mono_size` must be a whole number from 8 to 72.") and is not written. A size or shell typed into its field is written when Return is pressed, when the field is left or when the window closes, not at each key, so typing 80 does not write the 8 on the way; the reason a value is refused is shown as it is typed. The step buttons and the Up and Down arrows write a size at once. Before writing, the window reads the new text back with the terminal's own parser; a file that does not parse now is not written to at all, and the window says so, so it can be fixed by hand. The window shows what the terminal read from the file, after its usual reload, so the file stays the one source of the settings. Choose file asks for a theme or font file with the system's file chooser (on Linux, `zenity` or else `kdialog`; Windows has no chooser yet, and the row says to set the path in the file); a file that cannot be used is refused in its row and nothing is written. The file is written whole: the new text goes to a file next to it that is then renamed over it, so the terminal never reads half a file. When the settings file is a symbolic link, the file it points to is replaced and the link stays; the file keeps its permissions. The policy file's settings are not in the window and it cannot write the policy file.

**Opening the file.** Open settings file, at the foot of the Settings window, opens the file with its default app: on macOS through `open`, on Linux through `xdg-open`; the window does not wait for the app. If the file does not exist, Bright creates it with the default values first. An existing file is never replaced. When the file cannot be opened, the terminal window shows the terminal's own notice in the notification area, never in the trust margin, saying why, and prints the same on standard error: there is no home directory (`HOME` is not set or is empty), in which case nothing is created; the file could not be created; or `xdg-open` is not installed or ends in failure (for example when no app is set for the file). The notice goes when it is pressed or after four seconds. Windows has no way to open the file yet: Open settings file there shows a notice saying so.

**Checking it.** `bright --show-settings` prints the file that was read, the settings that apply and a notice for anything left out, and exits. A normal run prints the same notices on standard error.

**Applying changes.** Theme, font, copy-on-select and smooth-scrolling changes apply to every open tab within a quarter second. A changed shell or shell-integration setting applies to tabs opened afterwards; Bright does not restart a program that is already running. A change to the system's appearance also takes effect at once. A change made in the Settings window applies the same way.
