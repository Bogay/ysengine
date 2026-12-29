**Desktop windows run on winit 0.31**, with fixes for input methods on macOS and Wayland. A pen moves
and clicks the mouse. On Linux with X11 a notch of the wheel no longer counts twice with some
devices, and a monitor that stands on its side may list its `size` as if it lay flat. When a game turns
the input method off while the player is still composing on Wayland, the unfinished text is dropped.
