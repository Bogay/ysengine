;; What the programs may call, the same in the VM and in Babashka.
(def log (atom []))
(defn tap [x n] (swap! log conj n) x)

;; NaN, only for the programs that compare with it.
(def nan (- (* 1e200 1e200) (* 1e200 1e200)))

;; Keep an infinity out, which gives NaN: `sort` puts one elsewhere, and `quot` of one is an error in Clojure.
(defn small [x] (if (and (float? x) (not (and (> x -1e200) (not (> x 1e200))))) 1.5 x))
