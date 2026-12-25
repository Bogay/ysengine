**New shaders no longer freeze a game's window on Linux and Windows with Vulkan.** A window now
opens once the shaders of its first frame are built, and the engine builds the others in the
background while the game runs. Until a shader is ready, an edited one draws as it did before the
edit, a post pass leaves the picture as it is and any other draw with it is left out; a hosted game
stays out of its viewport, so what the hosting game draws under the viewport shows. Screenshots,
movies and tests, and the browser and macOS versions, wait for every shader as before.
