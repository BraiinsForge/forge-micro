# stratum-v1

`stratum-v1` is the Stratum V1 adapter of the firmware: the wire format
and a `MiningClient` that `stratum-client` drives. It is `no_std` and
uses no `alloc`.

## Build and test

Run the commands from the workspace root:

```sh
nix develop .#host -c cargo test -p stratum-v1
```

`examples/client_probe.rs` connects the adapter to a pool. Its doc
comment states the variables that it reads:

```sh
nix develop .#host -c cargo run --example client_probe -p stratum-v1
```

## Documentation

The crate doc in `src/lib.rs` states the two layers of the crate.
