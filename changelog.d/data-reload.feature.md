**Data files reload too.** Saving a file in `data/` while a game runs runs `init` again with the new
`env.data`: the state is kept, and a bad file stops the game with its error until it is fixed
([docs/commands.md](docs/commands.md#commands)).
