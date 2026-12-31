**`auth/known` signs out a session whose account is gone.** A gay-server app that deletes accounts
puts this middleware after `session/load` ([docs/plugins/auth.md](docs/plugins/auth.md)). The
github-sign-in sample uses it.
