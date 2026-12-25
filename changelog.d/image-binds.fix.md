**Shaders that read images draw faster.** What a `defshader` with `image(...)` needs of its
images was made anew for every draw of every frame; now it is made once and kept while the images
stay the same. A 3D game with many meshes under such a shader gains most, in the browser above all.
