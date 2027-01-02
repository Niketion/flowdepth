# Benchmarking

Use the pinned toolchain and lockfile. Compare runs using the same machine, profile, feature set and workload. Record both commits and separate cold starts from warmed runs. Interleave baseline and candidate when the change is close to measurement noise.

```sh
cargo bench --locked -p flowsurface-exchange --bench market_data
cargo bench --locked -p flowsurface-data --bench domain_hotpaths
cargo bench --locked -p flowsurface-data --bench e2e_replay
cargo test --release -p flowsurface-exchange --locked ws_backpressure_replay_benchmark -- --ignored --nocapture
cargo test --release --bin flowsurface --all-features --locked bench_replay -- --ignored --nocapture
```

Exchange tests exercise transport and market normalization. Domain tests measure aggregation and storage paths. Replay and soak runs exercise sustained ingestion in the data crate and in the application pipeline. Start with the workload relevant to the change. Inspect workload definitions before comparing absolute times across revisions.

[Historical benchmark evidence](../archive/reengineering/BENCHMARKS.md) records milestone environments and results. Report new measurements separately with their commit and environment.
