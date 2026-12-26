**The LDtk and Aseprite importers are installed when you need them.** They no longer come with the
engine. **Breaking** for a script that runs `ldtk-import` or `aseprite-import`: run
`gay pkg add --editor ldtk-import` (or `aseprite-import`) once on that machine. In a window the editor offers
it when a project has such files. Scenes, atlases and clips imported before work as they are
([docs/ldtk.md](docs/ldtk.md), [docs/aseprite.md](docs/aseprite.md)).
