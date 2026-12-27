**Audio buses that share a reverb.** A bus can send a part of its sound to other buses: `sends: {room: 0.3}`
in config's `buses:`, changed live with `set-bus("drums" "sends" {"room" 0.5} "fade" 0.1)`, so many
buses share one reverb or echo ([docs/prelude/sound.md](docs/prelude/sound.md#sharing-a-reverb)).
