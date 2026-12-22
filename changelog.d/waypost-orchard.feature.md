**Waypost keeps a world from someone else up to date.** Its Orchard (3) is a signed game package
from `orchard.example`; the world-update package asks before 2.0.0 writes the shared key
`apples`, and Y swaps it in while you play, with 1.0.0's state (`examples/games/waypost/orchard.sh`).
After "later", a version that wants more is asked about again only after the wait, not at every
look.
