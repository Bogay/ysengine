"""The game's source files in load order, for web/serve.py and
web/build-artifact.sh (crates/gay-core/src/game/ `sources` and `game_texts` on the desktop)."""
import json
import os
import re

# The built-in plugins (plugins/<name>/ in the repository), next to web/.
PACKAGES = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..', 'plugins')

# In config `requires:`, every folder in the game's plugins/ (the editor;
# crates/gay-formats/src/plugin_manifest.rs ALL_LOCAL).
ALL_LOCAL = 'plugins/*'


def requires_in_source(text):
    """The names in one-line `requires: [a, b]` lists (crates/gay-formats/src/plugin_manifest.rs
    requires_in_source), not in comment lines."""
    out = []
    for line in text.splitlines():
        if line.lstrip().startswith('#'):
            continue
        for m in re.finditer(r'requires["\']*\s*:*\s*\[([^\]]*)\]', line):
            out += [short_name(i.strip('"\'')) for i in re.split(r'[,\s]+', m.group(1)) if i.strip('"\'')]
    return out


def short_name(name):
    """A plugin's short name from a name or full id (bogay.dev/trail: trail),
    as crates/gay-formats/src/plugin_manifest.rs short_name."""
    d, slash, n = name.partition('/')
    return n if slash and '.' in d else name


def builtin_files(name):
    """A built-in plugin's .ys files and plugin.yaml, sorted."""
    d = os.path.join(PACKAGES, name)
    return sorted(f for f in os.listdir(d)
                  if os.path.isfile(os.path.join(d, f)) and (f.endswith('.ys') or f == 'plugin.yaml'))


def manifest_requires(path):
    """The names a plugin.yaml's requires: lists: [a, b] or a block list
    under it (- a, - name: b)."""
    out = []
    if not os.path.isfile(path):
        return out
    block = False
    for line in open(path, encoding='utf-8'):
        if line.startswith('requires'):
            out += [short_name(r) for r in re.findall(r'[\w./-]+', line.split(':', 1)[1]) if r not in ('name', 'version')]
            block = True
        elif block and line[:1] in ' \t-#\n':
            out += [short_name(r) for r in re.findall(r'[\w./-]+', line.split('#', 1)[0]) if r not in ('name', 'version')]
        else:
            block = False
    return out


def own_plugins(game_dir):
    """The game's plugins/<name>/ folders, sorted."""
    p = os.path.join(game_dir, 'plugins')
    return [n for n in (sorted(os.listdir(p)) if os.path.isdir(p) else []) if os.path.isdir(os.path.join(p, n))]


def wanted_plugins(game_dir):
    """The plugins a game loads, (its own folders, built-in), each sorted
    (crates/gay-formats/src/plugin_manifest.rs wanted): those config `requires:` in its main.ys
    names, and what they require in their plugin.yaml. A folder of the
    game's own stands in for the built-in of its name; one nothing
    requires isn't loaded."""
    builtin = set(os.listdir(PACKAGES)) if os.path.isdir(PACKAGES) else set()
    own = own_plugins(game_dir)
    main = os.path.join(game_dir, 'main.ys')
    todo = requires_in_source(open(main, encoding='utf-8').read()) if os.path.isfile(main) else []
    if ALL_LOCAL in todo:
        todo += own
    local, out = [], []
    while todo:
        n = todo.pop()
        if n in local or n in out:
            continue
        if n in own:
            local.append(n)
            todo += manifest_requires(os.path.join(game_dir, 'plugins', n, 'plugin.yaml'))
        elif n in builtin:
            out.append(n)
            todo += manifest_requires(os.path.join(PACKAGES, n, 'plugin.yaml'))
    return sorted(local), sorted(out)


def game_sources(game_dir):
    """The game's src/*.ys and the plugins/<name>/*.ys files of the plugins
    it requires, by file name (src/ first on a tie), as paths relative to
    the game folder, then the plugins' plugin.yaml manifests; the page puts
    the code in load order from the manifests (web/engine.js orderSources)
    and loads main.ys after it. Built-in plugins come in as plugins/<name>/<file> too, which
    serve.py and build-artifact.sh serve from the repository's plugins/."""
    def ys_in(rel):
        d = os.path.join(game_dir, rel)
        names = os.listdir(d) if os.path.isdir(d) else []
        return [f'{rel}/{f}' for f in names if f.endswith('.ys') and os.path.isfile(os.path.join(d, f))]
    files = ys_in('src')
    own, packages = wanted_plugins(game_dir)
    for name in own:
        files += ys_in(f'plugins/{name}')
    files += [f'plugins/{n}/{f}' for n in packages for f in builtin_files(n) if f.endswith('.ys')]
    files = sorted(files, key=lambda f: (f.rsplit('/', 1)[1], not f.startswith('src/'), f))
    # Then each plugin's manifest (crates/gay-core/src/game/ plugin_manifests); the page
    # reads them apart from the code (web/engine.js loadSources).
    for name in own:
        if os.path.isfile(os.path.join(game_dir, 'plugins', name, 'plugin.yaml')):
            files.append(f'plugins/{name}/plugin.yaml')
    files += [f'plugins/{n}/plugin.yaml' for n in packages if 'plugin.yaml' in builtin_files(n)]
    return files


def source_path(game_dir, name):
    """Where a name game_sources gave is on disk: the game's own file, or a
    built-in plugin's when the game has no folder of that plugin."""
    parts = name.split('/')
    if len(parts) > 2 and parts[0] == 'plugins' and not os.path.isdir(os.path.join(game_dir, 'plugins', parts[1])):
        return os.path.join(PACKAGES, *parts[1:])
    return os.path.join(game_dir, name)


# The data folders a game (and each package) has, as crates/gay-core/src/scenes.rs KINDS.
SCENE_KINDS = ('scenes', 'prefabs', 'animations', 'tilesets', 'particles', 'vfx')


def game_packs(game_dir):
    """The game's plugins, for pack:// addresses (crates/gay-core/src/packs.rs all): each
    plugins/<name>/ folder it requires, then the built-in plugins it
    requires, as (name, folder, path relative to the game folder as the page
    asks for it)."""
    own, packages = wanted_plugins(game_dir)
    out = [(n, os.path.join(game_dir, 'plugins', n), f'plugins/{n}') for n in own]
    out += [(n, os.path.join(PACKAGES, n), f'plugins/{n}') for n in packages]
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
    (crates/gay-core/src/scenes.rs reads them natively). A package's data files come in
    under their pack://<pack>/<name> address, and its string tables as
    "pack-lang": [{locale: text}], which the page puts under the game's."""
    out = {kind: yaml_texts(os.path.join(game_dir, kind)) for kind in SCENE_KINDS + ('lang',)}
    # data/*.yaml and .yml: the page parses them into env.data (web/engine.js).
    # Keyed by file name, not stem, so cards.yaml next to cards.yml reaches the
    # page as two files (an error there, as in crates/gay-core/src/save.rs read_data).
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
    # dialogue/*.yarn: Yarn scripts, as text (crates/gay-core/src/scenes.rs read_dialogue).
    d = os.path.join(game_dir, 'dialogue')
    if os.path.isdir(d):
        out['dialogue'] = {f[:-5]: open(os.path.join(d, f), encoding='utf-8').read()
                           for f in sorted(os.listdir(d)) if f.endswith('.yarn') and os.path.isfile(os.path.join(d, f))}
    # story/*.ir.json: AVG stories from avgc, as text (crates/gay-core/src/scenes.rs read_text).
    d = os.path.join(game_dir, 'story')
    if os.path.isdir(d):
        out['story'] = {f[:-len('.ir.json')]: open(os.path.join(d, f), encoding='utf-8').read()
                        for f in sorted(os.listdir(d))
                        if f.endswith('.ir.json') and len(f) > len('.ir.json') and os.path.isfile(os.path.join(d, f))}
    return {'yaml': out}


# Folders a web export leaves out of files.json (crates/gay/src/packages/bundle.rs web): the
# player's own (saves/, user/) and what a game doesn't read while it runs.
NOT_SHIPPED = ('saves', 'user', 'tests', 'out')
# The export's own files in game/, which take the place of the game's.
EXPORT_FILES = ('data.json', 'scenes.json', 'sources.json', 'files.json')


def game_files(game_dir):
    """[[path, size]] of the game folder's files a web export ships and lists
    in files.json, sorted (crates/gay/src/packages/bundle.rs game_files); no dotfiles."""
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


def _scalar(v):
    """A one-line YAML scalar's text: plain, 'single' ('' is ') or "double"
    (JSON escapes); None when it is not one (a flow map, a YS expression)."""
    v = v.strip()
    if v.startswith("'") and v.endswith("'") and len(v) > 1:
        return v[1:-1].replace("''", "'")
    if v.startswith('"') and v.endswith('"') and len(v) > 1:
        try:
            return json.loads(v)
        except ValueError:
            return None
    if not v or v[0] in '[{&*!|>%@`':
        return None
    return v.split(' #', 1)[0].rstrip()


def game_about(game_dir):
    """{"title", "about"} from the plain `title:` and `about:` lines of the
    `defn config()::` block in a game's main.ys, for game lists (the
    studio's games.json). The config is code, so this reads only literal
    one-line values in the block's own lines; a key it can't read is left
    out. Plain names a game's folder can't find stay out too."""
    out = {}
    try:
        lines = open(os.path.join(game_dir, 'main.ys'), encoding='utf-8').read().splitlines()
    except OSError:
        return out
    inside = False
    for line in lines:
        if line.startswith('defn config()::'):
            inside = True
            continue
        if not inside:
            continue
        if not line.startswith('  '):
            if line.strip():
                break
            continue
        m = re.fullmatch(r'  (title|about):(?!:)\s*(.*)', line)
        if m:
            v = _scalar(m.group(2))
            if v:
                out[m.group(1)] = v
    return out


def games_list(games_root):
    """[{"name", "title", "about"}] of the games in games_root (each folder
    with a main.ys), by name: the studio's games.json."""
    out = []
    for n in sorted(os.listdir(games_root)):
        d = os.path.join(games_root, n)
        if os.path.isfile(os.path.join(d, 'main.ys')):
            out.append({'name': n, **game_about(d)})
    return out
