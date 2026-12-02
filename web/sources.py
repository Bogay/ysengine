"""The game's source files in load order, for web/serve.py and
web/build-artifact.sh (src/game.rs `sources` and `game_texts` on the desktop)."""
import os
import re

# The built-in packages (packages/<name>/), next to web/.
PACKAGES = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'packages')


def requires_in_source(text):
    """The names in one-line `requires: [a, b]` lists (src/plugin_manifest.rs
    requires_in_source)."""
    out = []
    for line in text.splitlines():
        for m in re.finditer(r'requires["\']*\s*:*\s*\[([^\]]*)\]', line):
            out += [i.strip('"\'') for i in re.split(r'[,\s]+', m.group(1)) if i.strip('"\'')]
    return out


def builtin_files(name):
    """A built-in package's .ys files and plugin.yaml, sorted."""
    d = os.path.join(PACKAGES, name)
    return sorted(f for f in os.listdir(d)
                  if os.path.isfile(os.path.join(d, f)) and (f.endswith('.ys') or f == 'plugin.yaml'))


def wanted_packages(texts, own):
    """The built-in packages a game loads (src/plugin_manifest.rs
    wanted_packages): those its `requires:` name, and theirs, without the
    ones it has its own plugins/<name>/ of."""
    builtin = set(os.listdir(PACKAGES)) if os.path.isdir(PACKAGES) else set()
    todo = [n for t in texts for n in requires_in_source(t) if n in builtin]
    out = []
    while todo:
        n = todo.pop()
        if n in out or n in own:
            continue
        m = os.path.join(PACKAGES, n, 'plugin.yaml')
        if os.path.isfile(m):
            # requires: [a, b] or a block list under it (- a, - name: b).
            block = False
            for line in open(m, encoding='utf-8'):
                if line.startswith('requires'):
                    todo += [r for r in re.findall(r'[\w.-]+', line.split(':', 1)[1]) if r in builtin]
                    block = True
                elif block and line[:1] in ' \t-#\n':
                    todo += [r for r in re.findall(r'[\w.-]+', line.split('#', 1)[0]) if r in builtin]
                else:
                    block = False
        out.append(n)
    return sorted(out)


def game_sources(game_dir):
    """The game's src/*.ys and plugins/<name>/*.ys files in load order
    (src/game.rs `sources`: by file name, src/ first on a tie, then plugins
    by name), as paths relative to the game folder, then the plugins'
    plugin.yaml manifests; main.ys loads after the code. Built-in packages
    the game requires come in as packages/<name>/<file>, which serve.py and
    build-artifact.sh serve from the repository's packages/."""
    def ys_in(rel):
        d = os.path.join(game_dir, rel)
        names = os.listdir(d) if os.path.isdir(d) else []
        return [f'{rel}/{f}' for f in names if f.endswith('.ys') and os.path.isfile(os.path.join(d, f))]
    files = ys_in('src')
    p = os.path.join(game_dir, 'plugins')
    own = [n for n in (sorted(os.listdir(p)) if os.path.isdir(p) else []) if os.path.isdir(os.path.join(p, n))]
    for name in own:
        files += ys_in(f'plugins/{name}')
    texts = [open(os.path.join(game_dir, f), encoding='utf-8').read() for f in files + ['main.ys']
             if os.path.isfile(os.path.join(game_dir, f))]
    packages = wanted_packages(texts, own)
    files += [f'packages/{n}/{f}' for n in packages for f in builtin_files(n) if f.endswith('.ys')]
    files = sorted(files, key=lambda f: (f.rsplit('/', 1)[1], not f.startswith('src/'), f))
    # Then each plugin's manifest (src/game.rs plugin_manifests); the page
    # reads them apart from the code (web/engine.js loadSources).
    for name in own:
        if os.path.isfile(os.path.join(p, name, 'plugin.yaml')):
            files.append(f'plugins/{name}/plugin.yaml')
    files += [f'packages/{n}/plugin.yaml' for n in packages if 'plugin.yaml' in builtin_files(n)]
    return files


def source_path(game_dir, name):
    """Where a name game_sources gave is on disk."""
    if name.startswith('packages/'):
        return os.path.join(PACKAGES, name[len('packages/'):])
    return os.path.join(game_dir, name)
