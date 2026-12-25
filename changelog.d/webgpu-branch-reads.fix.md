**Chrome no longer goes black over an image read in a branch.** A shader (`defshader` or
`defshader-glsl`) that reads an image or takes a derivative in an `if` that depends on the pixel
drew on the desktop, but Chrome with WebGPU refused it, and with it all the 3D or 2D it was drawn with. The
browser now draws it as the desktop does.
