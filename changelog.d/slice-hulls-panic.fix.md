**`mesh-hulls` no longer stops the engine on a mesh the decomposition gives up on.** parry's
convex decomposition panicked on some meshes (Glimmerward's demo crashed when Sever cut the mound).
With `max: 1` the [slice plugin](docs/slice.md) now builds the one hull from the mesh's points; with
more, a failure answers with that one hull, except in the browser, where the page still stops.
