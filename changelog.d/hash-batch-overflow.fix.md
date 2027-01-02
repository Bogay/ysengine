**A player's `hash` message can't break the desync check.** An online game compares state hashes with
the other players. A message made up with a huge `every` was read as hashes for ticks that don't exist,
and stopped a build with overflow checks. Only its newest hash counts now.
