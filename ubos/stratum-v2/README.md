# stratum-v2

`stratum-v2` is the Stratum V2 adapter of the firmware: a `MiningClient`
over the `micro-sv2` library that `stratum-client` drives. It is `no_std`
and uses no `alloc`.

## Build and test

Run the commands from the workspace root:

```sh
nix develop .#host -c cargo test -p stratum-v2
```

`examples/client_probe.rs` connects the adapter to a pool. Its doc
comment states the variables that it reads:

```sh
nix develop .#host -c cargo run --example client_probe -p stratum-v2
```

## Documentation

The crate doc in `src/lib.rs` states what the crate wraps and what the
caller gives it.
