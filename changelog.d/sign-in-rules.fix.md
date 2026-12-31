**Stricter sign-in on gay-server.** The auth and email-link plugins count an IPv6 address by its
network, link codes have 8 characters, a GitHub or OpenID Connect sign-in has to end with the account
it began with, and `session/csrf` refuses a form from another site also when nobody is signed in
([docs/plugins/session.md](docs/plugins/session.md)).
