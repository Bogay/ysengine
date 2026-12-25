**A hosted game that opens or closes no longer rebuilds every shader.** The engine built the
pipelines of all shaders again, the host's and every open game's, each time a hosted game with
shaders opened or closed, which froze the picture. A shader that didn't change now keeps its
pipelines; reloading code that changes one shader builds that one only.
