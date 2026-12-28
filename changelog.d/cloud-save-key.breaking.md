**`cloud-save` signs in with the engine's own key.** **Breaking:** its secret is named `player-key.<host>` instead of
`cloud-save`, so a player of a game that used the plugin before signs in again, or the game passes `"secret" "cloud-save"`.
The last device of an account gets a `"last-device"` event before it signs out, and a 401 no longer forgets the key.
