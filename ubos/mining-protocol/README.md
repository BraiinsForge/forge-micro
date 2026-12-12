# mining-protocol

`mining-protocol` defines the contract between the protocol adapters
`stratum-v1` and `stratum-v2` and the integration layer `stratum-client`.
It is `no_std` and uses no `alloc`. A firmware does not use it directly.

## Build and test

Run the command from the workspace root:

```sh
nix develop .#host -c cargo test -p mining-protocol
```

## Documentation

The crate doc in `src/lib.rs` states what the crate defines. The rustdoc
of `MiningClient` in `src/client.rs` states the trait that an adapter
implements.
