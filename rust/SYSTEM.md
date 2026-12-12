# RoadWeaver on Horizon

The package root is `rust/`. The identifier, version, licence and feature
data follow the Java 26.3 branch. The Rust implementation follows the
original village planning, grading, bridge and tunnel rules. See the
repository's NOTICE for upstream acknowledgments.

## Generation

`src/bind.rs` attaches a weak handle to the logical server's Overworld
generator during `native_level_load`, including a parked Overworld.
`src/lib.rs` registers the native feature type, drops the network on
level unload and validates the feature seed before writing. The shipped
biome modifier invokes the feature once at the top-layer decoration step.
The feature context has no dimension ID. The Overworld biome tag controls
where it runs, so custom dimensions that reuse those biomes need review.

`src/survey.rs` uses the 26.3 village placement constants and asks a
generator worker to verify actual starts before routing. It uses no live
chunk loads. Custom structure sets and changes to village spacing need
a matching predictor. `src/plan.rs` limits candidate links to two sectors
per axis and 2,048 blocks, checks for intermediate villages and runs
A* in a five-lane corridor. An edge reads at most 1,285 terrain columns.
The bounded caches are shared across decoration workers for one session.

`src/place.rs` checks each column before cutting or filling it. Roads use
stone bricks or sandstone and bridges use planks with log piers. Five-block
tunnels follow the upstream default of off. A data pack can set
`"tunnels": true` next to `"type"` in the road feature JSON. Protected
columns, unsupported drops, long water crossings or an impassable
corridor may leave gaps. No automatic retrofitting of saved chunks is
performed. The configuration UI, manual links, custom structures,
decorative structures, lights, signs and map screen are outside this port.

## Verification

Run `cargo test --lib --offline` from the package with its pinned SDK.
Check the native hook in an isolated developer instance with
`horizon-launcher native-build --trust-native-code .`. In a disposable
test world compare neighboring chunks in reversed generation orders,
check a village pair, river and ridge and verify terrain outside the
planned corridor. Never use a player save for verification.

When Country Roads is present and enabled, detach RoadWeaver’s network at level load. Reopen with Country Roads disabled to restore the RoadWeaver generator.
