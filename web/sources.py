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


# The data folders a game (and each package) has, as src/scenes.rs KINDS.
SCENE_KINDS = ('scenes', 'prefabs', 'animations', 'tilesets', 'particles', 'vfx')


def game_packs(game_dir):
    """The game's packages, for pack:// addresses (src/packs.rs all): each
    plugins/<name>/ folder, then the built-in packages it requires, as
    (name, folder, path relative to the game folder as the page asks for it)."""
    p = os.path.join(game_dir, 'plugins')
    own = sorted(n for n in (os.listdir(p) if os.path.isdir(p) else []) if os.path.isdir(os.path.join(p, n)))
    out = [(n, os.path.join(p, n), f'plugins/{n}') for n in own]
    files = [f for f in game_sources(game_dir) if f.startswith('packages/')]
    for n in sorted({f.split('/')[1] for f in files}):
        out.append((n, os.path.join(PACKAGES, n), f'packages/{n}'))
    return out


def yaml_texts(d):
    """{stem: text} of the .yaml and .yml files in folder d."""
    files = sorted(os.listdir(d)) if os.path.isdir(d) else []
    return {os.path.splitext(f)[0]: open(os.path.join(d, f), encoding='utf-8').read()
            for f in files if f.endswith(('.yaml', '.yml'))}


def game_scenes(game_dir):
    """scenes/, prefabs/, animations/, tilesets/, particles/, vfx/ and
    lang/*.yaml and data/*.yaml as text, {"yaml": {kind: {name: text}}}, plus input.yaml's
    text as "input" when there is one and dialogue/*.yarn as "dialogue" (story/*.ir.json as "story"): the page parses them with js-yaml
    (src/scenes.rs reads them natively). A package's data files come in
    under their pack://<pack>/<name> address, and its string tables as
    "pack-lang": [{locale: text}], which the page puts under the game's."""
    out = {kind: yaml_texts(os.path.join(game_dir, kind)) for kind in SCENE_KINDS + ('lang',)}
    # data/*.yaml and .yml: the page parses them into env.data (web/engine.js).
    # Keyed by file name, not stem, so cards.yaml next to cards.yml reaches the
    # page as two files (an error there, as in src/save.rs read_data).
    dd = os.path.join(game_dir, 'data')
    out['data'] = {f: open(os.path.join(dd, f), encoding='utf-8').read()
                   for f in (sorted(os.listdir(dd)) if os.path.isdir(dd) else []) if f.endswith(('.yaml', '.yml'))}
    out['pack-lang'] = []
    for name, d, _ in game_packs(game_dir):
        for kind in SCENE_KINDS:
            out[kind].update({f'pack://{name}/{k}': v for k, v in yaml_texts(os.path.join(d, kind)).items()})
        lang = yaml_texts(os.path.join(d, 'lang'))
        if lang:
            out['pack-lang'].append(lang)
    for f in ('input.yaml', 'input.yml'):
        if os.path.isfile(os.path.join(game_dir, f)):
            out['input'] = open(os.path.join(game_dir, f), encoding='utf-8').read()
            break
    # dialogue/*.yarn: Yarn scripts, as text (src/scenes.rs read_dialogue).
    d = os.path.join(game_dir, 'dialogue')
    if os.path.isdir(d):
        out['dialogue'] = {f[:-5]: open(os.path.join(d, f), encoding='utf-8').read()
                           for f in sorted(os.listdir(d)) if f.endswith('.yarn') and os.path.isfile(os.path.join(d, f))}
    # story/*.ir.json: AVG stories from avgc, as text (src/scenes.rs read_text).
    d = os.path.join(game_dir, 'story')
    if os.path.isdir(d):
        out['story'] = {f[:-len('.ir.json')]: open(os.path.join(d, f), encoding='utf-8').read()
                        for f in sorted(os.listdir(d))
                        if f.endswith('.ir.json') and len(f) > len('.ir.json') and os.path.isfile(os.path.join(d, f))}
    return {'yaml': out}


# Folders a web export leaves out of files.json (src/bundle.rs web): the
# player's own (saves/, user/) and what a game doesn't read while it runs.
NOT_SHIPPED = ('saves', 'user', 'tests', 'out')
# The export's own files in game/, which take the place of the game's.
EXPORT_FILES = ('data.json', 'scenes.json', 'sources.json', 'files.json')


def game_files(game_dir):
    """[[path, size]] of the game folder's files a web export ships and lists
    in files.json, sorted (src/bundle.rs game_files); no dotfiles."""
    out = []
    for root, dirs, files in os.walk(game_dir):
        rel = os.path.relpath(root, game_dir)
        rel = '' if rel == '.' else rel.replace(os.sep, '/') + '/'
        dirs[:] = [d for d in dirs if not d.startswith('.') and not (rel == '' and d in NOT_SHIPPED)]
        for f in files:
            p = rel + f
            if f.startswith('.') or p in EXPORT_FILES or p == 'bundle.ignore':
                continue
            out.append([p, os.path.getsize(os.path.join(root, f))])
    return sorted(out)
