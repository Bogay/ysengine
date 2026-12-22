**A save writes only what changed.** Saving a scene, prefab or any other YAML file over one that is
there (the editor, `fs-write-yaml`) keeps the comments, blank lines, quotes and one-line entities of
everything you didn't edit, where it used to write the whole file again without its comments.
