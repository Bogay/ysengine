"""The game's source files in load order, for web/serve.py and
web/build-artifact.sh (src/game.rs `sources` on the desktop)."""
import os


def game_sources(game_dir):
    """The game's src/*.ys and plugins/<name>/*.ys files in load order
    (src/game.rs `sources`: by file name, src/ first on a tie, then plugins
    by name), as paths relative to the game folder, then the plugins'
    plugin.yaml manifests; main.ys loads after the code."""
    def ys_in(rel):
        d = os.path.join(game_dir, rel)
        names = os.listdir(d) if os.path.isdir(d) else []
        return [f'{rel}/{f}' for f in names if f.endswith('.ys') and os.path.isfile(os.path.join(d, f))]
    files = ys_in('src')
    p = os.path.join(game_dir, 'plugins')
    for name in sorted(os.listdir(p)) if os.path.isdir(p) else []:
        if os.path.isdir(os.path.join(p, name)):
            files += ys_in(f'plugins/{name}')
    files = sorted(files, key=lambda f: (f.rsplit('/', 1)[1], f.startswith('plugins/'), f))
    # Then each plugin's manifest (src/game.rs plugin_manifests); the page
    # reads them apart from the code (web/engine.js loadSources).
    for name in sorted(os.listdir(p)) if os.path.isdir(p) else []:
        if os.path.isfile(os.path.join(p, name, 'plugin.yaml')):
            files.append(f'plugins/{name}/plugin.yaml')
    return files
