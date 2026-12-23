**A broken glTF file is an error, not a crash.** An accessor whose `count` or offsets went past
its buffer could make the engine run out of memory or stop.
