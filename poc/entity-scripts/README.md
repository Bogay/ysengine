# Entity script API：設計草案與 PoC

狀態：**設計討論中，尚未定案，也還沒進 prelude。** 這個資料夾是一份可以跑的 PoC，用來驗證「在 entity 上掛 YS script」的 API 形狀。全部是純 YS，引擎沒有任何修改（基於 main `11c218d`）。

歡迎直接對這個 branch 提意見。

## 怎麼跑

```bash
cargo build --release
target/release/gay test poc/entity-scripts/game     # 74 個檢查
target/release/gay run  poc/entity-scripts/game     # 滑鼠移動 hero
poc/entity-scripts/bench.sh                         # 1000 個 entity 的每 tick 成本
python3 poc/entity-scripts/extract.py poc/entity-scripts/game/main.ys   # 不執行遊戲讀出 schema
```

| 檔案 | 內容 |
|---|---|
| `game/src/10-script.ys` | `scripts-step`、`scripts-step-tree`、`scripts-deliver`、`scripts-draw`、`scene-scan`、訂閱（listens）與相對位址 |
| `game/src/15-defscript.ys` | `defscript` macro（props schema、emits、hook 寫在同一個區塊） |
| `game/src/20-tick.ys` | `tick-run` 與具名 stage 列表 |
| `game/main.ys` | 示範遊戲：60 個 chaser、一個 hero、一排用 dither 點亮的燈 |
| `game/tests/design.ys` | 設計承諾的每一點各有檢查 |
| `bench/`、`bench.sh` | 四種寫法的計時 |
| `extract.py` | 用一般的 YAML parser 從 `.ys` 讀出 script 宣告 |

## 設計原則

保留引擎原本的模型：entity 是純資料、狀態更新是純函數、結果是確定的。Script 不是掛在物件上的可變物件，而是「依名字找到的一組純函數」。

1. **Script 只有一種：map。** 每個 hook 讀的是 tick 開始時凍結的狀態，只回傳自己的新 entity。
2. **要影響別人就發事件。** 事件在同一個 tick 內依固定順序處理。
3. **需要循序的演算法另外寫。** 用 `scene-scan`（明寫順序和 carry），不混進 script。

第 1 點的好處是：script 之間互不可見，所以執行順序不影響結果。改 entity 的 id 不會改變行為，之後也能平行執行。測試裡把走訪順序整個倒過來，狀態和事件完全相同。

## 宣告一個 script

```yaml
defscript chaser:
  props::
    speed: {type: number, default: 60, min: 0, max: 200}
    reach: {type: number, default: 6}
  emits:: [hit]
  defn step(e ctx in):
    hero =: get(ctx.s.entities "hero")
    p =: toward(e.pos hero.pos (e.props.speed * in.dt))
    e2 =: assoc(e "pos" p)
    near? =: (abs(p.0 - hero.pos.0) + abs(p.1 - hero.pos.1)) < e.props.reach
    =>: if(near? emit(e2 "hit" {"to" "hero" "damage" 1}) e2)
  defn draw(e ctx): vector(hash-map("rect" vector((e.pos.0 - 3) (e.pos.1 - 3) 6 6) "color" "#e0556a"))
```

Entity 用名字指定它：`{id: c1, script: chaser, props: {speed: 80}}`。狀態裡只有名字，沒有函數。

- `props::` 和 `emits::` 是 YS 的資料模式，內容是純 YAML，所以 editor、lint、LSP 不用執行遊戲就能讀到（`extract.py` 示範了這點）。Entity 沒寫的 prop 會用 `default` 補上。
- Hook 是一般的 `defn`，依名字認：

| Hook | 簽名 | 什麼時候呼叫 |
|---|---|---|
| `step` | `(e ctx in) -> e` | 每個 tick |
| `on-NAME` | `(e ev ctx) -> e` | 收到寄給這個 entity、名為 NAME 的事件 |
| `spawn` | `(e ctx) -> e` | 第一次被 step 之前，一次 |
| `draw` | `(e ctx) -> draw commands` | `scripts-draw` |

- 每個 hook 回傳自己的 entity。回傳 `nil` 表示不變，回傳 `fx(e effect...)` 可以送出音效等 effect。
- `ctx` 在整個 step 期間不變。`ctx.s` 是凍結的狀態，其餘是遊戲在 gather 函數裡每 tick 算一次、所有 script 共用的唯讀資料（空間索引、world pose、彙總值）。
- 有寫 `emits` 的 script 發出沒列的事件會在執行時報錯。

## 事件、訂閱、相對位址

Script 在自己身上 `emit`，`scripts-step` 收走並加上 `"from"`，依 id 排序。帶 `"to"` 的事件先到目標的 `on-NAME` hook，之後仍交給現有的 `events-run` 全域 handler。

模型只有一種機制：**有 `on-NAME` hook 的 entity 可以收到 `NAME` 事件**，收到哪些由兩個條件決定：

1. 事件的 `to` 是自己：不用宣告就會收到。`to` 不是「命令某個 entity」，而是縮小範圍用的路由鍵。
2. 事件沒有 `to`，而且發送者列在自己的 `listens` 裡。

很多互動其實不需要事件：受影響的一方可以在自己的 step 裡直接讀凍結狀態（例如 hero 自己數有幾個 chaser 貼著它）。事件留給「瞬間發生、只該處理一次」的事。

**訂閱是接收者身上的資料**，不是函數呼叫：

```yaml
defscript door:
  defn step(e ctx in): if(get(e "open") emit(e "opened") e)   # 不寫 to，不知道誰在聽

defscript lamp:
  defn on-opened(e ev ctx): assoc-in(e ["props" "on"] true)
```

```yaml
- id: lamp1
  script: lamp
  listens: {opened: [door1, door2]}
```

`listens` 依事件名稱列出要聽的發送者：一個 id、`..`（parent）、`*`（children）或 `all`（任何人）。

- `defscript` 裡可以寫 `listens::` 當作這個 script 所有 entity 的預設（例如零件預設聽 `..`），entity 上的設定會和它合併（同一個事件名稱，兩邊列的發送者都聽）。entity 不能拿掉預設的發送者；真的需要例外時，在 `on-NAME` 裡看 `ev.from` 或自己的 prop 決定要不要理。
- 動態訂閱：hook 改掉自己 entity 的 `listens` 就是訂閱或取消訂閱，會跟著存檔和 rollback。有兩個小 helper，`listen(e name sender)` 和 `unlisten(e name sender)`，都只是回傳改過 `listens` 的 entity：

  ```yaml
  defscript seeker:
    defn spawn(e ctx): listen(e "opened" "g1")
    defn step(e ctx in):
      cond:
        get(e "want"): listen(dissoc(e "want") "opened" get(e "want"))
        get(e "drop"): unlisten(dissoc(e "drop") "opened" get(e "drop"))
        else: e
    defn on-opened(e ev ctx): assoc(e "heard" conj(get(e "heard" []) ev.from))
  ```

  在 `spawn` 或 `step` 裡訂閱，同一個 tick 發出的事件就收得到，因為事件是在 step 之後才分送。因為是合併，`listen` 不會讓 script 的預設消失；`unlisten` 只能拿掉 entity 自己加的。
- 「誰聽誰」的索引只在當 tick 有未指定對象的事件時才建。

**handler 名稱**維持 `on-NAME` 的慣例（`on-X` 就是處理 X 的 handler），這樣 state 只存名字、工具不用執行遊戲就能列出 script 能接什麼、打錯名字在載入時就報錯。要重用邏輯時，把它寫成一般的 `defn`，讓兩個 hook 各呼叫一次。要讓某一條接線進別的 handler 時，在 `listens` 那一筆加 `as`：

```yaml
- id: bell
  script: bell
  listens: {opened: [door1, {from: door2, as: ring}]}
```

`door1` 的 `opened` 進 `on-opened`，`door2` 的進 `on-ring`（事件本身的 `name` 不變）。hook 裡的寫法是 `listen(e "opened" "door2" "ring")`。

> 較早的另一種做法 `signals`（接線寫在發送者身上）已經從 PoC 拿掉，因為新增接收者不該需要改發送者；它的 `as` 改由上面這個寫法接手。

**相對位址**讓寫在 prefab 裡的 script 和接線在每個實例都有效：

| `to` | 意思 |
|---|---|
| `..` | parent（沒有就丟掉） |
| `*` | 每個直接的 child，依 id 順序各一份 |
| 一個名字 | 最近的同名 entity：先找自己的 child，再找同一個 prefab 實例裡的，最後才是全域的 id |

不做自動冒泡。

## 階層（parent 和 child）

- Step 回傳的是 local 值，和狀態裡存的一致。
- Child 不會比 parent 晚一個 tick：world pose 從不儲存，是讀取時用 parent 的新位置合成的。
- Script 要讀 world pose，就在 gather 放 `scene-world-all(s)`。那是上個 tick 的 pose。
- Child 需要 parent「這個 tick」的結果時，把 `scripts-step` 換成 `scripts-step-tree`：依樹的深度一層一層跑，parent 先，每層仍是對凍結狀態的 map。Script 不用改。測試裡有炮塔朝世界座標瞄準的例子。

## 循序的演算法：scan

```yaml
# 一排燈做 1D error diffusion：每盞燈只能全亮或全暗，捨入誤差傳給下一盞。
defn dither-lamp(err e):
  want =: e.props.level + err
  on =: want >= 0.5
  vector: (want - if(on 1 0)) assoc-in(e ["props" "on"] on)

defn lamps-dither(s in): first(scene-scan(s lamp-ids(s) 0 dither-lamp))
```

`scene-scan(s ids init f)` 依你給的順序呼叫 `f(carry e) -> [carry e']`。後面的 entity 只能透過 carry 看到前面的結果。

## 每個 tick 的 pipeline

```yaml
pipeline =:
  tick-stages:
    vector("scripts" tick-scripts(scripts gather))
    vector("events" tick-events(scripts handlers))
    vector("lamps" lamps-level)
    vector("dither" lamps-dither)

defn update(s in): tick-run(s in pipeline)
```

每個 stage 是 `(s in) -> s` 或 `fx(s effect...)`。順序就是列表的順序，沒有排程器，也沒有依賴分析。`tick-before`、`tick-after`、`tick-without` 依名字增刪 stage。

## 量到的成本

1000 個會移動的 entity，headless，每 tick 的 update 時間（`bench.sh`，雲端容器 4 核，數字會浮動）：

| 寫法 | ms/update |
|---|---|
| 手寫 `update-vals` | 2.4 |
| `scripts-step` | 3.4 |
| `scripts-step` 放在 `tick-run` 裡 | 3.6 |
| `scripts-step-tree` | 5.1 |

`scripts-step` 分兩趟：第一趟用 `update-vals` 只呼叫 step，第二趟只處理有發事件、有 effect 或有 spawn hook 的少數 entity。第一趟就是之後可以平行的部分。

## 還沒做、還沒驗證的

- 真正的平行執行。目前只驗證了「順序無關」；ysc 的值是 `Rc`，VM 用 thread-local，瀏覽器是單一 wasm thread，所以需要另外設計 runtime。
- Scene 檔和 editor：PoC 的 entity 是程式碼建出來的，inspector、接線 UI 都沒碰。
- Lint 和 LSP 還不認得 `defscript`，所以 hook 裡的名稱不會被檢查。
- Hook 內的錯誤行號、debugger 中斷點、hot reload 時 script 註冊表的行為。
- `emits` 的 payload schema 只是存著，沒有拿來驗證。
- 沒有「被刪除時」的 hook；`*` 每個事件都掃過全部 entity；bone 上的 child 和 3D 階層沒試。
- 瀏覽器上的數字。

## 已知要注意的地方

- `on-NAME` hook 同一個 tick 可能被呼叫很多次（hero 同時被多個 chaser 打到），要寫成能承受。
- Script 不能共用 `s.seed` 取亂數（那是循序的），要用 entity id 加 tick 推出自己的種子。
- `listens` 裡的發送者 id 不存在時，那一筆就靜靜地沒作用，需要 `scene-check` 和 editor 檢查。
