**Models with many windows no longer stall the Model tool.** The model plugin cuts faces into
triangles with the native `csg-triangles`, so the mesh of a wall with 32 windows takes a few
milliseconds instead of about 4 seconds, and `model-collider` gains as much. An outline that touches
itself keeps all its triangles.
