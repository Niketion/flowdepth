# Troubleshooting

| Symptom | Check |
| --- | --- |
| Waiting for a market | Choose a supported venue and instrument in the market drawer and confirm its stream is connected. |
| Footprint history is sparse | Verify the pane's market, basis and [trade history source](market-data.md#historical-trades). Confirm the exchange or server covers the requested interval. |
| Gaps after reconnect | Check the connectivity state and wait for eligible backfill. Exchange coverage and stream gaps can limit recovery. |
| Workspace failed to restore | Back up the data directory. Inspect the startup warning and the saved-state backups before replacing any file. See [recovery behavior](../architecture/persistence.md). |
| Update check returned no package | Check the build's channel and the release assets for your platform. Availability is separate from the version comparison. |
| Need to reproduce a setup issue | Use an isolated `FLOWSURFACE_DATA_PATH` and a minimal layout. Record the OS, application version and relevant settings. |

Include a concise reproduction and redacted logs in a GitHub issue. Remove tokens, proxy credentials and private server details. Use the private channel in the [security policy](../../SECURITY.md) for sensitive reports.
