**64 lights in a 3D scene.** A 3D scene uses up to 64 `light3d` lamps at a time instead of 8, and
only those that reach something in the picture count. Each part of the picture works out only the
lamps that reach it. A game that already sent more than 8 now shows more of them lit.
