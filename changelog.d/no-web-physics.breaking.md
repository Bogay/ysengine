**Breaking: `gay bundle --web` has no `--allow-missing`, and `scripts/build-web.sh physics` is gone.** Physics is part of the
engine's own browser module, so a web export has one module and always runs a physics game. What to change: build with
`scripts/build-web.sh`, and drop `--allow-missing`.
