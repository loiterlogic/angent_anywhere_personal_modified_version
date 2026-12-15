# Agents Anywhere (personal fork)

A trimmed self-hosted deployment copied from
[anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere),
keeping only what this setup actually uses:

- **Server** (`server/`): runs on one VM and serves the API, realtime channels,
  session storage, and the DSH plugin login page.
- **Connector** (`connector/`): runs on the work machine, started by the DSH
  plugin (or the CLI), and exposes local Codex / DSH / Antigravity (agy) /
  Raccoon sessions to the Server.
- **Android** (`android/`): the mobile client used day to day.
- **DSH plugin login page**: served same-origin by the Server
  (`server/agent_server/web/index.html`). It only handles account login and the
  OAuth callback; it is not a web console.

There is **no** web console and no Electron desktop client; both were removed.
`contracts/`, `docker/`, and `logo/` hold protocol, deployment, and icon assets.

## Running it

1. Start the Server on the VM with Compose (see [docker/README.md](docker/README.md)).
2. Open the DSH plugin and point it at the Server address. The plugin opens the
   browser login page; after login it starts the local Connector.
3. Connect the Android app to the same Server address to watch and drive sessions.

Deployment address, accounts, change log, and environment pitfalls live in
[PROJECT.md](PROJECT.md). Working rules: [AGENTS.md](AGENTS.md).

## Development

Each subproject installs and checks independently:

- Server: `cd server && uv run ruff check . --exclude .venv && uv run pytest -q`
- Connector: `cd connector && uv run ruff check connector tests && uv run pytest -q`
- Android: `cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug`

Sync to the VM with `./sync-to-vm.sh` (`--prod` rebuilds the image).

## License

Modified from Apache-2.0 licensed Agents Anywhere; original copyright and
license are retained.
