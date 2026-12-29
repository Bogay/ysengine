**Cloud saves on your own server, beside its other plugins.** [`cloud-save`](docs/plugins/cloud-save.md) has a server half
(`cloud-save/ROUTES`) that keeps slots for the accounts of the `auth` plugin, with limits for each game and a screen for
the operator. A game that gives `"save-version"` leaves a save from a newer version of itself alone and gets an
`"update-needed"` event to ask the player to update.
