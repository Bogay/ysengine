(defn msg [e]
  (clojure.string/trim-newline (first (clojure.string/split (str (ex-message e)) #"\n+GLJ Stack:"))))
(defn canon [x]
  (cond
    (map? x) (let [m (meta x)
                   pos (when-let [p (:< m)] (str "@" (first p) "." (second p) " "))
                   d (when (:yamlscript/data m) "D")]
               (str d pos "{" (clojure.string/join ", " (map (fn [[k v]] (str (pr-str k) " " (canon v))) (sort-by (fn [[k _]] (pr-str k)) x))) "}"))
    (or (vector? x) (seq? x)) (str "[" (clojure.string/join " " (map canon x)) "]")
    ;; pr-str, minus Glojure's pr-str bug that mangles U+2028, U+2029 and U+FEFF
    (string? x) (str "\"" (clojure.string/escape x {\" "\\\"", \\ "\\\\", \newline "\\n", \tab "\\t",
                                                    \return "\\r", \formfeed "\\f", \backspace "\\b"}) "\"")
    :else (pr-str x)))
(defn front-oracle* [src]
  (let [events (yamlscript.parser/parse src)
        groups (yamlscript.compiler/parse-events-to-groups events)
        n (count groups)]
    (loop [[evs & more] groups, ctx {:first nil :last nil :init nil}, out [], i 1]
      (let [ctx (assoc ctx :first (= i 1) :last (>= i n))
            r (try
                (let [[node ctx2] (yamlscript.composer/compose evs ctx)
                      res (try (canon (yamlscript.resolver/resolve node))
                               (catch Exception e (str "ERROR " (msg e))))]
                  [ctx2 (str "C " (canon node) "\nR " res)])
                (catch Exception e [ctx (str "C ERROR " (msg e))]))
            out (conj out (first (rest r)))]
        (if (seq more) (recur more (first r) out (inc i)) (clojure.string/join "\n" out))))))

(defn front-oracle [src]
  (try (front-oracle* src) (catch Exception e (str "PARSE ERROR " (msg e)))))
(defn compile-oracle [src]
  (try (yamlscript.compiler/compile src) (catch Exception e (str "ERROR " (msg e)))))
