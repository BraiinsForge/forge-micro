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

The fan follows the rail during the stop, and the flag only while the
rail is on. `ubos-mining` cuts the rail on the flag. `ubos-cooling`
reads the cut from the PSU handle. It then keeps the fan at full
for `RAIL_OFF_HOLD`, and after that it runs the fan at the floor while
the flag is still set. The fan follows the control again when
`ubos-mining` starts to enable the rail. This is a decision: the
flag stays set until the operator acknowledges it, and a board with no
power makes no heat, so the hold carries the heat of the mining away
and the floor is enough for the time the board waits for the operator.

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
