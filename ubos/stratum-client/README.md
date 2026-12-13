# stratum-client

`stratum-client` runs one pool session over a `MiningClient` adapter and
gives its work to the chip side through an `AsicSession`. It is `no_std`
and uses no `alloc`.

## Build and test

Run the command from the workspace root:

```sh
nix develop .#host -c cargo test -p stratum-client
```

## Documentation

The crate doc in `src/lib.rs` states what the crate owns. Its "Usage"
section has an example that the tests compile.
