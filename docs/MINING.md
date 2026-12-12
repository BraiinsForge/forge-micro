# Mining: the overheat stop

This file holds the one section of the mining backend whose facts belong
to more than one crate: the overheat stop. The rustdoc of `ubos_mining`
holds the rest: the tasks on its crate root, the chains in
`ubos_mining::chain`, and the state machine and the other stops in
`ubos_mining::miner`.

## The overheat stop

`ubos-thermal` is the only owner of the overheat state, which is its
dangerous temperature flag. What sets the flag and what clears it is
the module doc of `ubos/ubos-thermal/src/danger.rs`.
`Handle::is_dangerous()` reads the flag, and
`Handle::subscribe_dangerous()` returns a receiver of it. `ubos-mining`
stops while the flag is set.

`ubos-mining` cuts the rail on the flag. The crate doc of
`ubos/ubos-cooling/src/lib.rs` says how `ubos-cooling` reads the cut,
and when the fan follows the control again. The docs of `Dangerous`,
`Hold` and `Idle` in `ubos/ubos-cooling/src/machine.rs` say what the fan
does in each state.

The operator acknowledges the flag with
`POST /api/system/thermal/clear`. The API calls `Handle::acknowledge()`
and then sends `Start` to the manager, so a stop that the operator
holds ends with the overheat stop.

A bare `POST /api/system/start` while the flag is set is refused with
409, because `Start` alone clears only the stop of the operator and
leaves mining stopped.

The web UI reads only the dominant reason. The API reports the flag as
`dangerousTemperature` in front of every reason that the manager
holds. `UserRequest` is reported only when the flag is clear and
nothing else holds the mask. The order of the reasons of the manager
is `PRIORITY` in `ubos/ubos-manager/src/stop.rs`, which
`StopReasons::dominant` walks.
