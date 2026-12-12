# host-runner

`host-runner` runs the tasks of the firmware as a Linux process, over a
TAP device on a development host or over a raw socket on the miniminer.

## Build and run on a development host

`setup-network` creates the TAP device `tap0` and the NAT rules. Run it
one time after each boot. It asks for `sudo` when it needs it.

```sh
setup-network up     # create tap0 and enable forward and NAT
setup-network down   # remove the rules and delete tap0
```

`TAP_NAME`, `HOST_PREFIX` and `HOST_SUBNET` change its defaults.

```sh
nix develop .#host -c cargo run -p host-runner
```

The default IP address of the runner is `192.168.69.2`. Use it to make
sure that the runner answers:

```sh
ping 192.168.69.2
curl http://192.168.69.2/
curl http://192.168.69.2:8081/metrics
```

The default log filter is `info`. Set `RUST_LOG` to change it, for
example `RUST_LOG=debug,smoltcp=info`.

The build takes the first pool from the `POOL_*` variables. The table of
the variables is in `../../docs/SETUP.md`.

```sh
POOL_HOST=172.65.65.63 \
POOL_PORT=3333 \
POOL_USER=<braiins-account>.<worker> \
POOL_PASSWORD=x \
nix develop .#host -c cargo run -p host-runner
```

## Build and run on the miniminer

The `bmm` shell builds for the miniminer, and its cargo runner
`host-runner-run` copies the binary to the target and runs it there as
root.

| Variable       | Flag         | Default    |
|----------------|--------------|------------|
| `BMM_HOST`     | `--hostname` | required   |
| `BMM_USER`     | `--user`     | `root`     |
| `BMM_PASSWORD` | `--password` | key auth   |

```sh
BMM_HOST=10.x.x.x nix develop .#bmm -c cargo run -p host-runner
BMM_HOST=10.x.x.x nix develop .#bmm -c env RUST_LOG=debug cargo run -p host-runner
```

The runner sends `RUST_LOG`, `RUST_BACKTRACE` and each `INJECT_*`
variable to the process on the target. `host-runner-run --help` shows
the other flags. `AFPACKET_IF` names the interface, and its default is
`eth0`.

## Documentation

The crate doc in `src/main.rs` states the transport of each
architecture, the MAC rule and the source of the pool config.
