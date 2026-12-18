# Local usrvclock patch

This is the Rust library from [usrvclock-rs at 7d84775](https://gitlab.com/lumifaza/usrvclock-rs/-/tree/7d847750d5ddbe969d34dbc5875a03b95c2ce16e),
the submodule revision in Inferno 5b1c9d1. Both upstream licenses are included.

The root Cargo patch replaces Inferno's copy in both spin2dante images.
The modified async Unix datagram receive loop lives in src/reconnect.rs.
The library also includes minor warning and whitespace cleanups. The clock
math, wire protocol and direct hardware clock path are unchanged.

When updating Inferno, check that the upstream async client recovers after
server replacement and run the clock_reconnect integration test. Remove
the patch, vendored crate and Docker COPY steps once upstream covers this.
