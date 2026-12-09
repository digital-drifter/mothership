# Recorded-session corpus

Raw terminal output from real programs, recorded with `msctl record` (the seed of the screen
when recording began, then every byte the program wrote). `corpus.rs` feeds each file to a
terminal, takes that terminal's seed, feeds the seed to a fresh one, and expects the two to match.

File names are `<name>.<cols>x<rows>.bin`; the size is read from the name.

All files were recorded in a 120x40 session, from a scratch folder under `/tmp` and, except for
`claude`, with an empty environment (`HOME` and `USER` set to neutral values) so that no real
user, host or folder name appears in the bytes. Each file was searched for the home path, user
name, host name and `@` addresses before it was committed. Re-record rather than edit a file by
hand: an edit can shift offsets inside an escape sequence.

| File | How it was made |
| --- | --- |
| `vim.120x40.bin` | `vim -n -u NONE -N --cmd 'syntax on'` on a 60-line text file: page down twice, page up, `:split`, `G`, switch window, half page down, `:vsplit`, insert text. Left running. |
| `less.120x40.bin` | `git log --all --color=always --graph --decorate` of a throwaway 160-commit repo, piped into `less -R`: page down twice, back, half page down, search, next match. |
| `top.120x40.bin` | macOS `top -pid <pid> -stats pid,command,cpu,mem` watching a lone `sleep 600` (so the process list holds only that known process) for about 6 seconds, then the session was killed while top was still drawing. The machine-wide header lines (counts, load, memory totals) are top's own and carry nothing about what is installed. |
| `ls.120x40.bin` | `CLICOLOR_FORCE=1 ls -laG /usr/bin` (first 45 lines) and `/private/etc`, coloured output scrolling past the screen. |
| `build.120x40.bin` | `cargo build -vv -p msd` in a copy of this workspace under `/tmp` after touching the crate's sources, with vendored dependencies and a neutral `CARGO_HOME`: long wrapped command lines scrolling by. |
| `claude.120x40.bin` | Claude Code (`claude --model haiku --setting-sources project`) in a scratch git repo under `/tmp` holding one small Python file. One prompt asking it to read the file and change one line; recorded through the permission prompt with its diff view, approval, and the finished edit (the recording ends there, before `/exit`). |
