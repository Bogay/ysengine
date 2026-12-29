**Accounts for the players of a game.** The [`auth`](docs/plugins/auth.md#players-of-a-game) plugin has routes for a game whose players
type no name and no password: the engine's own key makes the account, and a code signs another device in. In an app with
accounts, [`creation-links`](docs/plugins/creation-links.md#with-accounts) lets every device of a player list and delete
their works. `server-key-name` names the one key a player has for a server; `creation-links` uses it, so a delete key
made before this version is no longer sent.
