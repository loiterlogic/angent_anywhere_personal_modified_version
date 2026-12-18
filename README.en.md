# Agents Anywhere (personal fork)

A trimmed self-hosted deployment copied from
[anywhere-labs/Agents-Anywhere](https://github.com/anywhere-labs/Agents-Anywhere),
keeping only what this setup actually uses:

- **Server** (`rust/aa-server`): runs on one VM and serves the API, realtime channels,
  session storage, and the DSH plugin login page.
- **Connector** (`rust/aa-connector`): runs on the work machine, started by the DSH
  plugin (or the CLI), and exposes local Codex / DSH / Antigravity Desktop (Bridge) /
  Raccoon sessions to the Server.
- **Android** (`android/`): the mobile client used day to day.
- **DSH plugin** (`dsh-plugin/`): account login, Connector management (bundled Rust
  binary), and usage.
- **DSH plugin login page**: served same-origin by the Server
  (`rust/aa-server/web/index.html`, embedded at compile time). It only handles account
  login and the OAuth callback; it is not a web console.

There is **no** web console and no Electron desktop client; both were removed. The
historical Python `server/` and `connector/` reference implementations were removed
as well. `contracts/`, `docker/`, and `logo/` hold protocol, deployment, and icon assets.

## Running it

1. Start the Server on the VM with Compose (see [docker/README.md](docker/README.md)).
2. Open the DSH plugin and point it at the Server address. The plugin opens the
   browser login page; after login it starts the local Connector.
3. Connect the Android app to the same Server address to watch and drive sessions.

Deployment address, accounts, change log, and environment pitfalls live in
[PROJECT.md](PROJECT.md). Working rules: [AGENTS.md](AGENTS.md).

## Development

Each subproject installs and checks independently:

- Rust (Server / Connector / contracts): `cd rust && cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
  (PostgreSQL integration tests use the disposable database from `scripts/run-aa-server-tests.sh`)
- DSH plugin: `cd dsh-plugin && node scripts/check-build.ts` (build first); unit tests:
  `node --import tsx --test tests/unit/*.test.ts`
- Android: `cd android && JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ./gradlew assembleDebug`

Sync to the VM with `./sync-to-vm.sh` (`--prod` rebuilds the image).

## License

Modified from Apache-2.0 licensed Agents Anywhere; original copyright and
license are retained.
