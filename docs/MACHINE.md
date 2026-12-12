# Board task shells

A board binary crate is a thin composition root: the descriptor of its
machine is data, and the crate supplies the bindings that data cannot
express. The rustdoc of `ubos_machine` describes that boundary and
calls the bindings the residue.

The task shells are part of that residue, and most of them are not. A
board takes each shell from a macro. That macro lives in the crate that
owns the loop the shell calls, beside the loop itself:
`ubos_core::watchdog_task!` sits next to
`ubos_core::watchdog::run_watchdog`. Two shells belong to no such
crate and stay in `ubos/ubos-firmware/src/tasks.rs`.

Three names are the exception, and a board can still declare them by hand:

`boot`, `mdns_task`, `stratum_client_task`.

`boot` is the composition root itself. `mdns_task` names per-board
consts, and `stratum_client_task` needs the board's own session type
and pool size.

The `board-skeleton-parity` check holds boards to that list. It also
fails a board that does not name `ubos_firmware::net::bring_up`,
`ubos_firmware::events::install` and `ubos_firmware::serve_all!`. A board
that writes its own boot sequence writes plain functions, which carry no
task attribute, so the name list alone cannot see it. A board with tasks
of its own names them at the call site in `nix/checks.nix`. Keep this
list and that call site level with each other. A comment line never
counts as naming a call.

A board that declares events of its own lists them nowhere. The
`events!` macro puts each definition in the link section `ubos_events`,
and the decode table is that section, so it holds the events of every
crate the image links. Two events of one name fail the link of the
image, and `install` records at each boot two names that share a code.
