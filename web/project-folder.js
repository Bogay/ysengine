// The studio's project as a folder for fs effects (web/fs.js): the scene
// editor in Scene mode (web/edit.js?studio) reads and saves the game's files
// through it, so it sees the studio's edits and its saves become edits too.
// The project keeps text only: images and other bytes it reads from the site
// and refuses to write; the site's own files can't be renamed or removed
// here, but files made in the studio can.
import { Folder } from './fs.js';
import { fileKind } from './project.js';

class NotFound extends Error {
  constructor() { super('not found'); this.name = 'NotFoundError'; }
}

export class ProjectFolder extends Folder {
  /** project: a web/project.js Project; changed(paths): called after a
   *  write, rename or remove, with the project paths it touched. */
  constructor(project, changed = () => {}) {
    super();
    this.project = project;
    this.changed = changed;
    this.dirs = new Set();     // folders mkdir made that hold no file yet
    this.bytes = new Map();    // path -> Uint8Array, the site's binary files once read
    this.kind = 'studio';
  }

  isDir(path) {
    if (path === '') return true;
    const pre = `${path}/`;
    return this.dirs.has(path) || [...this.project.paths(), ...this.dirs].some((k) => k.startsWith(pre));
  }

  async list(parts) {
    const path = parts.join('/');
    if (this.project.has(path) || !this.isDir(path)) throw new NotFound();
    const pre = path ? `${path}/` : '';
    const out = new Map();
    for (const k of this.project.paths()) {
      if (!k.startsWith(pre)) continue;
      const [name, ...rest] = k.slice(pre.length).split('/');
      if (!out.has(name)) out.set(name, rest.length ? { name, dir: true, size: 0 } : { name, dir: false, size: this.project.size(k) });
    }
    for (const k of this.dirs) {
      if (!k.startsWith(pre)) continue;
      const name = k.slice(pre.length).split('/')[0];
      if (name && !out.has(name)) out.set(name, { name, dir: true, size: 0 });
    }
    return [...out.values()];
  }

  async read(parts) {
    const path = parts.join('/');
    if (!this.project.has(path)) throw new NotFound();
    if (fileKind(path) === 'binary' && !this.project.isEdited(path)) return this.readBytes(parts);
    return this.project.read(path);
  }

  async readBytes(parts) {
    const path = parts.join('/');
    if (!this.project.has(path)) throw new NotFound();
    if (fileKind(path) !== 'binary' || this.project.isEdited(path)) {
      const v = await this.project.read(path);
      return typeof v === 'string' ? new TextEncoder().encode(v) : v;   // bytes: a zip's file
    }
    if (!this.bytes.has(path)) {
      const r = await this.project.fetchFn(this.project.url(path));
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      this.bytes.set(path, new Uint8Array(await r.arrayBuffer()));
    }
    return this.bytes.get(path);
  }

  async write(parts, text) {
    const path = parts.join('/');
    if (this.isDir(path)) throw new Error('is a folder');
    if (typeof text !== 'string') throw new Error('the studio keeps text files only: change images and other files in the desktop editor (gay-engine edit)');
    await this.project.write(path, text);
    this.changed([path]);
  }

  async exists(parts) {
    const path = parts.join('/');
    return this.project.has(path) || (parts.length > 0 && this.isDir(path));
  }

  /** Only files made in the studio: the site's files stay where they are. */
  site(path, what) {
    if (this.project.has(path) && !this.project.isNew(path)) throw new Error(`${what}: ${path} is one of the site's files, which the studio can't ${what}`);
  }

  async rename(parts, to) {
    const from = parts.join('/'), dest = to.join('/');
    if (!this.project.has(from)) {
      if (!this.dirs.has(from)) throw new NotFound();
      this.dirs.delete(from);
      this.dirs.add(dest);
      return;
    }
    this.site(from, 'rename');
    await this.project.write(dest, await this.project.read(from));
    await this.project.revert(from);
    this.changed([from, dest]);
  }

  async remove(parts) {
    const path = parts.join('/');
    if (this.project.has(path)) {
      this.site(path, 'remove');
      await this.project.revert(path);
      this.changed([path]);
      return;
    }
    if (!this.isDir(path)) throw new NotFound();
    const pre = `${path}/`;
    if ([...this.project.paths(), ...this.dirs].some((k) => k.startsWith(pre))) throw new Error('the folder is not empty');
    this.dirs.delete(path);
  }

  async mkdir(parts) {
    const path = parts.join('/');
    if (this.project.has(path)) throw new Error('a file is in the way');
    for (let i = 1; i <= parts.length; i++) this.dirs.add(parts.slice(0, i).join('/'));
  }
}
