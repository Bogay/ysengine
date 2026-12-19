# Portals

A 10-level first-person portal game, built entirely from editable
scenes to validate the Godot-style scene editor. Every level is
`scenes/level01.yaml` .. `level10.yaml`: walls, white portal panels,
cubes, buttons, doors, exits, hazards, moving platforms and turrets
are entities with colliders, physics bodies and attached scripts
(`defscript` in `main.ys`) with props you edit in the Inspector.
Doors listen to their buttons in the scene file (`listens:`).
Prefabs in `prefabs/` carry the repeated objects.

Open it in the Scene Editor, select a turret or a moving platform,
retune its props in the inspector, drag a panel somewhere else, then
play. The physics tool shows every collider and can preview the
physics and scripts.

## Controls

- Drag the mouse (either button): look around, left/right and
  up/down. A click also asks the browser to lock the mouse; while
  locked, plain mouse motion looks (Esc releases in a browser)
- Left / right click (not drag): place the blue / orange portal,
  locked or not (white panels only; F/G do the same without the
  mouse). The crosshair flashes green/red and a message explains
  a refused placement
- WASD + space: move and jump; arrows also turn
- E: pick up / drop a cube
- R: reset level; N/P: next/previous level; 1..0: jump to a level

## Levels

1. First steps — move, jump, exit
2. Through the blue — a pre-placed portal pair
3. Place your own — shoot both portals
4. Momentum — fall into a floor portal, fling across
5. Cube and button — weighted cube opens the door
6. Cube through — the cube route goes through a portal
7. Moving platform — ride over the hazard
8. Turret timing — cube and button under fire
9. Two rooms — two doors, two cubes, platform, turret
10. Finale — everything at once

## How it works

Portals are see-through: each disc is a mesh with a screen-space
shader (`portal-view`) sampling a group rendered into an image from a
virtual camera at the linked portal. Teleporting rotates velocity
through the pair (`portal-transform-vec`), so momentum is preserved
for the player and for cubes. Buttons send `opened`/`closed` events;
a door hears them because its scene entry says
`listens: {opened: [button1], closed: [button1]}`, so the same
button prefab works in every level. Turrets and hazards send `hurt`,
which the game's own handler turns into lost health. `update` is a
`tick-run` pipeline: look and fire, scripts, events, pickups,
portals, the player.

Limits: turrets have no line-of-sight test (range + period props
only); portal discs are flat ellipses on the panel, with no clipping
of geometry between the portals; one portal pair at a time.
