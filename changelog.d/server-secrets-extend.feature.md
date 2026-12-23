**A native plugin takes secrets in its own asks and signers.** A Rust crate compiled into a
gay-server of your own registers kinds of ask, with the places their bodies take a secret, and
signers for a fetch's headers (`gay_server::extend::register`): the server fills the handles in
and scrubs the answers as it does for its own
([docs/server.md](docs/server.md#secrets-in-a-native-plugin)).
