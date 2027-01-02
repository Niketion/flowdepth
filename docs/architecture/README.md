# Architecture

- [Application overview](overview.md) explains the Iced lifecycle and runtime state ownership.
- [Workspace boundaries](workspace.md) maps the six Cargo packages and dependency direction.
- [Market-data flow](market-data.md) traces transport, routing, shared series and historical recovery.
- [Persistence](persistence.md) covers saved state, templates, cache and credentials.
- [Rendering](rendering.md) covers chart models, GPU drawing, theme tokens and motion.

Use the [codebase map](../development/codebase-map.md) to find implementation entry points and tests. The [archive](../archive/reengineering/README.md) contains milestone decisions and their original context.
