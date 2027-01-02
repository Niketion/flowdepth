# Upstream integration

FlowDepth preserves the [Flowsurface](https://github.com/flowsurface-rs/flowsurface) history and attribution. `origin` is the FlowDepth repository. Use a separate `upstream` remote for the Flowsurface repository and keep changes to it out of release and consolidation operations.

1. Fetch both remotes and choose the exact upstream revision to integrate.
2. Start a dedicated branch from current `develop`. Inspect the merge base and upstream changes, and use `git merge-tree` to assess conflicts before editing.
3. Preserve upstream authorship and decide conflicts at the owning boundary. Pay particular attention to exchange event ordering, ticker and market identity, shared state and saved data formats.
4. Run the [quality gate](testing.md) and targeted migration, stream and rendering checks. Record the upstream revision, integration method and any compatibility impact in the PR.

See the [previous integration investigation](../archive/reengineering/UPSTREAM.md) for historical conflict evidence. Current conflicts and compatibility must be established against the selected revisions.
