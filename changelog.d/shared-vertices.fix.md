**Models whose parts share vertices draw much faster.** A `.glb` whose parts all point at one list
of vertices (VRoid avatars) no longer gets a copy of the list for each part, and a mesh drawn with
an outline is posed once a frame, not twice.
