**A game with a `feedback` canvas keeps up again after a slow frame.** In the ticks that no frame
shows, the engine drew every canvas of the view. Now it draws only those a `feedback` canvas can
read, so a game that puts its whole scene in a canvas (a pixel look, say) no longer draws the scene
several times for one picture.
