**A game that is heavy to draw no longer grinds to a halt in the browser.** The page drew after
every tick, whether or not the browser had shown the last frame. On a phone, or anywhere a frame took
longer to draw than a tick, frames piled up until hardly any reached the screen. A frame now waits
until the browser has shown the one before, while the ticks keep their rate.
