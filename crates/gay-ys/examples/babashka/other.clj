;; The Babashka side of examples/babashka: reads a program a line, runs it, answers with a line.
;; What we do differently on purpose is put right here, so that it never counts as a difference.

;; Our lists are worked out at once (README.md, "Laziness"), so an error in one always shows.
(defmacro at-once [& names]
  `(do ~@(for [n names]
           `(let [f# ~(symbol "clojure.core" (str n))]
              (defn ~n [& xs#] (doall (apply f# xs#)))))))
(at-once map filter remove keep mapcat map-indexed keep-indexed concat take-while drop-while
         interleave interpose distinct partition partition-all take take-nth drop drop-last flatten reductions)

;; `+` starts from 0, so -0.0 + -0.0 is 0.0; `add+` keeps the sign.
(def add+ +)
(let [f +] (defn + [& xs] (apply f 0 xs)))
;; Clojure lets (* nil) and (* "a") pass.
(let [f *] (defn * [& xs] (apply f 1 xs)))

;; What gives a lazy seq in Clojure gives a list here, and `peek` and `pop` take one.
(let [f peek] (defn peek [c] (if (seq? c) (first c) (f c))))
(let [f pop] (defn pop [c] (if (seq? c) (rest c) (f c))))

;; With a float, `rem` and `mod` are exact and what is left of -4.0 is -0.0, as in Java and Rust;
;; Clojure works them out from the rounded quotient.
(defn floats? [a b] (and (number? a) (number? b) (or (float? a) (float? b))))
(defn left [a b]
  (let [big (fn [x] (java.math.BigDecimal. (double x)))]
    (Math/copySign (Math/abs (double (clojure.core/rem (big a) (big b)))) (double a))))
(let [f quot]
  (defn quot [a b]
    (if (floats? a b)
      (let [q (if (zero? b) (f a b) (/ (double a) (double b)))] (Math/copySign (Math/floor (Math/abs q)) q))
      (f a b))))
(let [f rem] (defn rem [a b] (if (floats? a b) (left a b) (f a b))))
(let [f mod]
  (defn mod [a b]
    (if (floats? a b)
      (let [m (left a b)] (if (and (not (zero? m)) (not= (neg? m) (neg? b))) (+ m b) m))
      (f a b))))

;; `(- x)` is 0 - x, so (- 0.0) is 0.0; and -0.0 - 0 is -0.0, which Clojure works out as -0.0 + 0.
;; It also turns the smallest whole number round before it takes it away, which overflows.
(def sub+
  (let [f - one (fn [a b]
                  (cond (floats? a b) (f (double a) (double b))
                        (and (= b Long/MIN_VALUE) (int? a) (neg? a)) (clojure.core/+ a 1 Long/MAX_VALUE)
                        :else (f a b)))]
    (fn [& xs] (reduce one xs))))
(defn - ([x] (sub+ 0 x)) ([x & xs] (apply sub+ x xs)))

;; A float too big for a whole number gives the nearest one.
(let [f long]
  (defn long [x]
    (cond (not (float? x)) (f x) (>= x 9223372036854775807.0) Long/MAX_VALUE (<= x -9223372036854775808.0) Long/MIN_VALUE :else (f x))))

;; `contains?` of a list is false.
(let [f contains?] (defn contains? [c x] (if (seq? c) false (f c x))))

;; `partition-by` asks once for each item.
(let [f partition-by]
  (defn partition-by [by xs]
    (let [pairs (mapv (fn [x] [(by x) x]) xs)] (mapv (fn [part] (doall (map second part))) (f first pairs)))))

;; Every key is worked out, also of a list of one.
(let [f sort-by] (defn sort-by [by xs] (doseq [x xs] (by x)) (f by xs)))

;; nil is an empty text for the string functions.
(alias 'string 'clojure.string)
(def text (fn [f] (fn [& xs] (apply f (clojure.core/map (fn [x] (if (nil? x) "" x)) xs)))))
(doseq [n '[upper-case lower-case capitalize trim replace]]
  (alter-var-root (resolve (symbol "clojure.string" (str n))) text))

;; None of something that is no list is an error too.
(let [f take] (defn take [n xs] (when (< n 1) (seq xs)) (f n xs)))

;; YS's names for the operators, on numbers.
(def mul+ clojure.core/*) (def div+ /)
;; YS's `c.k`, which reads a place in a list too.
(defn get+ [c k]
  (cond
    (map? c) (when-let [e (some (fn [k] (find c k)) [k (str k) (keyword k)])] (val e))
    (sequential? c) (nth c k nil)
    :else (get c k)))

(defn show [x]
  (cond (nil? x) "nil"
        (boolean? x) (str x)
        (integer? x) (str x)
        (float? x) (if (Double/isNaN x) "f:nan" (format "f:%016x" (Double/doubleToRawLongBits x)))
        (ratio? x) "ratio"
        (char? x) (show (str x))
        (string? x) (str "\"" (apply str (clojure.core/map (fn [c] (if (or (< (int c) 32) (= c \") (= c \\)) (format "\\%02x" (int c)) c)) x)) "\"")
        (keyword? x) (str x)
        (symbol? x) (str "'" x)
        (map? x) (str "{" (clojure.string/join " " (sort (clojure.core/map (fn [[k v]] (str (show k) " " (show v))) x))) "}")
        (set? x) (str "#{" (clojure.string/join " " (sort (clojure.core/map show x))) "}")
        (vector? x) (str "[" (clojure.string/join " " (clojure.core/map show x)) "]")
        (seq? x) (str "(" (clojure.string/join " " (clojure.core/map show x)) ")")
        (instance? clojure.lang.Atom x) (str "atom " (show @x))
        :else "fn"))

(doseq [line (line-seq (java.io.BufferedReader. *in*))]
  (let [forms (mapv read-string (clojure.string/split line #" \|\| "))
        answer (fn [form]
                 (reset! log [])
                 (let [x (try (show (eval form)) (catch Throwable _ "error"))] (str x " " (show @log))))]
    (println (try (eval (first forms))
                  (clojure.string/join " | " (mapv answer (rest forms)))
                  (catch Throwable e (str "doesn't compile: " (ex-message e)))))
    (flush)))
