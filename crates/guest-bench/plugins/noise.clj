;; SPIKE: the same functions in the Clojure that YS compiles to (what ysc runs).
(defn ys-hash [ix iy]
  (let [h (bit-and (+ (* ix 1619) (* iy 31337)) 0x3ff)
        h (bit-and (+ (* h (+ (* h h 60493) 19990303)) 1376312589) 0x7fffffff)]
    (/ (double h) 2147483647.0)))

(defn ys-value [x y]
  (let [ix (floor x) iy (floor y)
        fx (- x ix) fy (- y iy)
        sx (* fx fx (- 3.0 (* 2.0 fx))) sy (* fy fy (- 3.0 (* 2.0 fy)))
        ix (long ix) iy (long iy)
        a (ys-hash ix iy) b (ys-hash (inc ix) iy)
        c (ys-hash ix (inc iy)) d (ys-hash (inc ix) (inc iy))
        top (+ a (* (- b a) sx))
        bot (+ c (* (- d c) sx))]
    (+ top (* (- bot top) sy))))

(defn ys-fbm [x y octaves]
  (loop [i 0 sum 0.0 amp 0.5 freq 1.0]
    (if (< i octaves)
      (recur (inc i) (+ sum (* amp (ys-value (* x freq) (* y freq)))) (* amp 0.5) (* freq 2.0))
      sum)))

(defn ys-centroid [points]
  (let [n (count points)
        sx (reduce + 0.0 (map #(get % "x") points))
        sy (reduce + 0.0 (map #(get % "y") points))
        d (max n 1)]
    {"x" (/ sx d) "y" (/ sy d) "n" n}))
