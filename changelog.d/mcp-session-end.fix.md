**A game linked to `gay mcp --listen` always hears that the session ended.** When the session
closed while it was asking the game whether it was still there, the game never got the goodbye:
it kept saying "can't link; trying again" instead of handing the game back.
