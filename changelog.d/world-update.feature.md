**The world-update package.** A hub that hosts signed worlds keeps them up to date while the
player is in them (`requires: [world-update]`): it reads each world's release statement, asks the
player once and again whenever a version wants more (http hosts, net, shared-state keys), lets a
version apply by itself after 48 hours, honours pins and yanks, tries the new version beside the
old one, hands the state over (`wu-handover` in the world), confirms it and can go back once.
Anything that fails leaves the old version playing. A world names the shared-state keys it wants
with the new config key `shared:`, and `"as" "release"` answers carry `now`
([docs/plugins/world-update.md](docs/plugins/world-update.md)).
