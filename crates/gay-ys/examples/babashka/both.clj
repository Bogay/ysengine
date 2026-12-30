;; What the programs may call, the same in the VM and in Babashka.
(def log (atom []))
(defn tap [x n] (swap! log conj n) x)

;; Keep NaN out, which `<`, `max` and `sort` don't treat as Clojure does: no divisor of 0, and no infinity.
(defn nz [x] (if (and (number? x) (zero? x)) 2 x))
(defn small [x] (if (and (float? x) (not (and (> x -1e200) (not (> x 1e200))))) 1.5 x))
