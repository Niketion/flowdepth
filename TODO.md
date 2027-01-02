# Engineering priorities

- Close any release candidate validation gaps using the [release checklist](docs/development/release-process.md) and record results against the publishable commit.
- Verify representative saved-layout upgrades and docking on supported desktop platforms when a manual run is authorized.
- On the next upstream sync, recheck venue adapters, stream and layout compatibility against the chosen upstream revision. Follow the [integration procedure](docs/development/upstream-integration.md).
- Re-run relevant [replay and soak workloads](docs/development/benchmarking.md) when changing queueing, shared history or rendering hot paths.

Historical milestone reports and results are in the [reengineering archive](docs/archive/reengineering/README.md).
