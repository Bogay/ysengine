**A new password signs the account out elsewhere.** **Breaking**: `auth/set-password` takes the current
password, `auth/set-password(req account current password k)`, which an account that has one must
give, and it deletes the account's API tokens. Call the new `session/end-others(req account answer)`
after it to end the account's other sessions ([docs/plugins/auth.md](docs/plugins/auth.md)).
