;; The server prelude: what main.ys needs beyond clojure.core and ys::std.
;; The game prelude (src/prelude) is all graphics, input and game state, and
;; none of it is loaded here. YS reads `ys.v0.json/load` as a chain of dots,
;; so the JSON functions get plain names.
(defn json-load [s] (ys.v0.json/load s))
(defn json-dump [x] (ys.v0.json/dump x))
