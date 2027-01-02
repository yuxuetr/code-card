// Zero-backend, CSP-safe browser Playground for `codecard_core.wasm`.
// Pure ES module using standard WebAssembly linear-memory ABI (zero dynamic evaluation).

import { loadCodeCardWasm } from "./codecard-wasm.js";

const SAMPLES = {
  heap: `version: "1.0"
meta:
  slug: "binary-heap-sandbox"
  title: "Binary Min-Heap Sift-Up · Level-Order Tree"
  subtitle: "Insert 1 into [2, 5, 4, 9, 7] -> bubble up to root"
  badges:
    - { text: "Push O(log n)", tone: "success" }
    - { text: "Binary Heap", tone: "accent" }
canvas:
  preset: "ppt-16x9"
  backdrop: "midnight"
  padding: 32
theme:
  preset: "tokyo-night"
  chrome: "macos"
card:
  kind: "sequence"
  filename: "src/heap.rs"
  language: "rust"
  progress_badge: true
  steps:
    - id: "compare"
      duration_ms: 2400
      title: "Step 1 · Compare child i=3 (1) with parent p=1 (5)"
      code: |
        pub fn sift_up(heap: &mut Vec<i32>, val: i32) {
          heap.push(val);
          let mut i = heap.len() - 1;
          while i > 0 {
            let p = (i - 1) / 2;
            if heap[i] >= heap[p] { break; }
            heap.swap(i, p);
            i = p;
          }
        }
      cursor: { match: "if heap[i] >= heap[p] { break; }" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "if heap[i] >= heap[p] { break; }" }
            tone: "accent"
      visual:
        placement: "auto"
        title: "MIN HEAP"
        note: "heap[3] = 1 < heap[1] = 5 -> swap with parent"
        items:
          - kind: "tree"
            label: "heap"
            nodes: ["2", "5", "4", "1", "7", "8"]
            show_indices: true
            pointers:
              - { name: "p", index: 1, tone: "info" }
              - { name: "i", index: 3, tone: "accent" }
            highlights:
              - { index: 1, tone: "info" }
              - { index: 3, tone: "accent", changed: true }
            active_edges: [3]
    - id: "swap_mid"
      duration_ms: 2600
      transition: "magic-move"
      transition_ms: 650
      title: "Step 2 · Swap heap[3] <-> heap[1]; compare i=1 with root 2"
      cursor: { match: "heap.swap(i, p);" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "heap.swap(i, p);" }
            tone: "warning"
      visual:
        placement: "auto"
        title: "MIN HEAP"
        note: "Value 1 rises to slot 1 -> still < root 2"
        items:
          - kind: "tree"
            label: "heap"
            nodes: ["2", "1", "4", "5", "7", "8"]
            show_indices: true
            pointers:
              - { name: "p", index: 0, tone: "info" }
              - { name: "i", index: 1, tone: "accent" }
            highlights:
              - { index: 0, tone: "info" }
              - { index: 1, tone: "warning", changed: true }
              - { index: 3, tone: "info", changed: true }
            active_edges: [1]
    - id: "settled"
      duration_ms: 2800
      transition: "magic-move"
      transition_ms: 650
      title: "Step 3 · Swap heap[1] <-> heap[0]; min-heap restored"
      cursor: { match: "while i > 0 {" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "while i > 0 {" }
            tone: "success"
      visual:
        placement: "auto"
        title: "MIN HEAP"
        note: "Every parent <= children: [1, 2, 4, 5, 7, 8]"
        items:
          - kind: "tree"
            label: "heap"
            nodes: ["1", "2", "4", "5", "7", "8"]
            show_indices: true
            pointers:
              - { name: "i", index: 0, tone: "success" }
            highlights:
              - { index: 0, tone: "success", changed: true }
              - { index: 1, tone: "info", changed: true }
            active_edges: [1]
            tone: "success"
`,
  dijkstra: `version: "1.0"
meta:
  slug: "dijkstra-sandbox"
  title: "Dijkstra Shortest Path · Weighted Graph Relaxation"
  subtitle: "Relax outgoing edges from settled source A -> B -> D"
  badges:
    - { text: "O((V+E) log V)", tone: "success" }
    - { text: "Graph", tone: "info" }
canvas:
  preset: "ppt-16x9"
  backdrop: "ocean"
  padding: 32
theme:
  preset: "catppuccin-mocha"
  chrome: "macos"
card:
  kind: "sequence"
  filename: "src/dijkstra.py"
  language: "python"
  progress_badge: true
  steps:
    - id: "pop_a"
      duration_ms: 2400
      title: "Step 1 · Pop A (d=0), relax A -> B (w=2) and A -> C (w=5)"
      code: |
        while pq:
          d, u = heapq.heappop(pq)
          for v, w in graph[u]:
            if d + w < dist[v]:
              dist[v] = d + w
              heapq.heappush(pq, (dist[v], v))
      cursor: { match: "if d + w < dist[v]:" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "if d + w < dist[v]:" }
            tone: "accent"
      visual:
        placement: "auto"
        title: "SHORTEST PATH"
        note: "Settled A (d=0): discover B (d=2) and C (d=5)"
        items:
          - kind: "graph"
            label: "G"
            layout: "coords"
            directed: true
            nodes:
              - { id: "A", badge: "d=0", x: 0.12, y: 0.50, tone: "success" }
              - { id: "B", badge: "d=2", x: 0.48, y: 0.18, tone: "accent", changed: true }
              - { id: "C", badge: "d=5", x: 0.48, y: 0.82, tone: "info", changed: true }
              - { id: "D", badge: "d=∞", x: 0.88, y: 0.50, dimmed: true }
            edges:
              - { from: "A", to: "B", weight: "2", active: true, tone: "accent" }
              - { from: "B", to: "A", weight: "6" }
              - { from: "A", to: "C", weight: "5", active: true, tone: "info" }
              - { from: "B", to: "D", weight: "3" }
              - { from: "C", to: "D", weight: "1" }
            pointers:
              - { name: "u", node: "A", tone: "success" }
    - id: "relax_b"
      duration_ms: 2600
      transition: "magic-move"
      transition_ms: 650
      title: "Step 2 · Pop B (d=2), relax B -> D (2 + 3 = 5)"
      cursor: { match: "dist[v] = d + w" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "dist[v] = d + w" }
            tone: "success"
      visual:
        placement: "auto"
        title: "SHORTEST PATH"
        note: "B (d=2) settled; B -> D improves dist[D] from ∞ to 5"
        items:
          - kind: "graph"
            label: "G"
            layout: "coords"
            directed: true
            nodes:
              - { id: "A", badge: "d=0", x: 0.12, y: 0.50, tone: "success" }
              - { id: "B", badge: "d=2", x: 0.48, y: 0.18, tone: "success" }
              - { id: "C", badge: "d=5", x: 0.48, y: 0.82 }
              - { id: "D", badge: "d=5", x: 0.88, y: 0.50, tone: "accent", changed: true }
            edges:
              - { from: "A", to: "B", weight: "2", tone: "success" }
              - { from: "B", to: "A", weight: "6", dimmed: true }
              - { from: "A", to: "C", weight: "5" }
              - { from: "B", to: "D", weight: "3", active: true, tone: "accent" }
              - { from: "C", to: "D", weight: "1" }
            pointers:
              - { name: "u", node: "B", tone: "accent" }
`,
  bsearch: `version: "1.0"
meta:
  slug: "binary-search-sandbox"
  title: "Binary Search · Closed Interval Invariant"
  subtitle: "nums = [2, 5, 8, 12, 16, 23, 38], target = 16"
  badges:
    - { text: "Time O(log n)", tone: "success" }
    - { text: "Space O(1)", tone: "info" }
canvas:
  preset: "ppt-16x9"
  backdrop: "ocean"
  padding: 32
theme:
  preset: "tokyo-night"
  chrome: "macos"
card:
  kind: "sequence"
  filename: "bsearch.py"
  language: "python"
  progress_badge: true
  steps:
    - id: "discard_left"
      duration_ms: 2600
      title: "Step 1 · nums[3] = 12 < 16 -> discard left half"
      code: |
        def binary_search(nums, target) -> int:
          lo, hi = 0, len(nums) - 1
          while lo <= hi:
            mid = (lo + hi) // 2
            if nums[mid] == target:
              return mid
            if nums[mid] < target:
              lo = mid + 1
            else:
              hi = mid - 1
          return -1
      cursor: { match: "lo = mid + 1" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "lo = mid + 1" }
            tone: "accent"
      values:
        - target: { match: "lo = mid + 1" }
          text: "lo: 0 -> 4 (mid=3)"
          tone: "info"
          changed: true
      visual:
        placement: "auto"
        title: "Sorted Search Space"
        note: "Invariant: target (if present) stays inside nums[lo..=hi]"
        items:
          - kind: "array"
            label: "nums"
            values: ["2", "5", "8", "12", "16", "23", "38"]
            pointers:
              - { name: "lo", index: 4, tone: "info" }
              - { name: "hi", index: 6, tone: "warning" }
              - { name: "mid", index: 3, tone: "accent", position: "bottom" }
            ranges:
              - { start: 4, end: 6, label: "search [4..6]", tone: "accent" }
            highlights:
              - { index: 0, dimmed: true }
              - { index: 1, dimmed: true }
              - { index: 2, dimmed: true }
              - { index: 3, dimmed: true }
    - id: "found"
      duration_ms: 2800
      transition: "magic-move"
      transition_ms: 600
      title: "Step 2 · Converge at mid = 4 and return"
      cursor: { match: "return mid" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "return mid" }
            tone: "success"
      values:
        - target: { match: "return mid" }
          text: "return 4 (nums[4] == 16)"
          tone: "success"
          changed: true
      visual:
        placement: "auto"
        title: "Sorted Search Space"
        note: "lo = hi = mid = 4 hits target 16 in O(log n) probes"
        items:
          - kind: "array"
            label: "nums"
            values: ["2", "5", "8", "12", "16", "23", "38"]
            pointers:
              - { name: "lo", index: 4, tone: "info" }
              - { name: "hi", index: 4, tone: "warning" }
              - { name: "mid", index: 4, tone: "success", position: "bottom" }
            ranges:
              - { start: 4, end: 4, label: "found @ 4", tone: "success" }
            highlights:
              - { index: 0, dimmed: true }
              - { index: 1, dimmed: true }
              - { index: 2, dimmed: true }
              - { index: 3, dimmed: true }
              - { index: 4, tone: "success", changed: true }
              - { index: 5, dimmed: true }
              - { index: 6, dimmed: true }
`,
  knapsack: `version: "1.0"
meta:
  slug: "dp-knapsack-sandbox"
  title: "0/1 Knapsack · 2D DP State Transition"
  subtitle: "items = [(1,1), (2,3), (3,4)], capacity W = 4"
  badges:
    - { text: "Time O(n·W)", tone: "accent" }
    - { text: "2D DP", tone: "success" }
canvas:
  preset: "ppt-16x9"
  backdrop: "slate"
  padding: 32
theme:
  preset: "dracula"
  chrome: "macos"
card:
  kind: "sequence"
  filename: "knapsack.py"
  language: "python"
  progress_badge: true
  steps:
    - id: "row2"
      duration_ms: 2800
      title: "Step 1 · Combine skip & take predecessors for dp[2][3]"
      code: |
        def knapsack(items, cap: int) -> int:
          n = len(items)
          dp = [[0] * (cap + 1) for _ in range(n + 1)]
          for i, (w, v) in enumerate(items, 1):
            for c in range(1, cap + 1):
              skip = dp[i - 1][c]
              take = dp[i - 1][c - w] + v if c >= w else 0
              dp[i][c] = max(skip, take)
          return dp[n][cap]
      cursor: { match: "dp[i][c] = max(skip, take)" }
      focus:
        mode: "spotlight"
        items:
          - target: { range: { start_match: "skip = dp[i - 1][c]", end_match: "dp[i][c] = max(skip, take)" } }
            tone: "accent"
      values:
        - target: { match: "dp[i][c] = max(skip, take)" }
          text: "dp[2][3] = max(1, 1+3) = 4"
          tone: "accent"
          changed: true
      visual:
        placement: "auto"
        title: "DP Table dp[i][c]"
        note: "Arrows connect predecessor cells dp[1][3]=1 and dp[1][1]=1"
        items:
          - kind: "matrix"
            label: "dp"
            row_headers: ["i=0", "w1,v1", "w2,v3", "w3,v4"]
            col_headers: ["c=0", "1", "2", "3", "4"]
            rows:
              - ["0", "0", "0", "0", "0"]
              - ["0", "1", "1", "1", "1"]
              - ["0", "1", "3", "4", "4"]
              - ["0", "-", "-", "-", "-"]
            active: { row: 2, col: 3 }
            sources:
              - { row: 1, col: 3 }
              - { row: 1, col: 1 }
            tone: "accent"
    - id: "row3"
      duration_ms: 2800
      transition: "magic-move"
      transition_ms: 600
      title: "Step 2 · Optimal solution dp[3][4] = 5"
      cursor: { match: "return dp[n][cap]" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "return dp[n][cap]" }
            tone: "success"
      values:
        - target: { match: "return dp[n][cap]" }
          text: "return 5"
          tone: "success"
          changed: true
      visual:
        placement: "auto"
        title: "DP Table dp[i][c]"
        note: "Pick item 1 (w=1,v=1) + item 3 (w=3,v=4) -> value 5"
        items:
          - kind: "matrix"
            label: "dp"
            row_headers: ["i=0", "w1,v1", "w2,v3", "w3,v4"]
            col_headers: ["c=0", "1", "2", "3", "4"]
            rows:
              - ["0", "0", "0", "0", "0"]
              - ["0", "1", "1", "1", "1"]
              - ["0", "1", "3", "4", "4"]
              - ["0", "1", "3", "4", "5"]
            active: { row: 3, col: 4 }
            sources:
              - { row: 2, col: 4 }
              - { row: 2, col: 1 }
            tone: "success"
`,
  ppt: `version: "1.0"
meta:
  slug: "tokio-mutex-guard"
  title: "Avoid Holding std::sync::Mutex Across .await"
  watermark: "@codecard · Pure Rust"
canvas:
  preset: "ppt-16x9"
  transparent: true
  min_font_size: 16
theme:
  preset: "tokyo-night"
  chrome: "macos"
card:
  kind: "single"
  filename: "src/worker.rs"
  language: "rust"
  line_start: 18
  code: |
    pub async fn send_metric(state: &AppState, value: u64) -> Result<()> {
      let payload = {
        let mut guard = state.counter.lock()?;
        *guard += value;
        guard.snapshot()
      }; // Drop guard before .await
      state.tx.send(payload).await?;
      Ok(())
    }
  focus:
    mode: "spotlight"
    items:
      - target: { range: { start_match: "let payload = {", end_match: "};" } }
        tone: "accent"
        badge: "1"
        label: "MutexGuard dropped cleanly inside inner scope"
`,
  social: `version: "1.0"
meta:
  slug: "social-gradient-dracula"
  title: "Zero-Copy Async Pipeline in Pure Rust"
  subtitle: "20 WCAG-AA themes + pure-vector linearGradient backdrops"
  watermark: "@codecard · github.com/codecard-rs/codecard"
canvas:
  preset: "ppt-16x9"
  padding: 40
  transparent: true
  backdrop: "sunset"
  min_font_size: 16
theme:
  preset: "dracula"
  chrome: "macos"
card:
  kind: "single"
  filename: "src/pipeline.rs"
  language: "rust"
  line_start: 1
  code: |
    pub async fn stream_frames(rx: &mut Receiver<Frame>, out: &mut impl Write) -> Result<usize> {
      let mut total = 0usize;
      while let Some(frame) = rx.recv().await {
        let rgba = frame.into_straight_rgba();
        out.write_all(&rgba)?;
        total += 1;
      }
      Ok(total)
    }
  focus:
    mode: "spotlight"
    items:
      - target: { range: { start_match: "let rgba =", end_match: "out.write_all" } }
        tone: "accent"
        badge: "1"
        label: "Zero temp files — stream RGBA straight into FFmpeg stdin"
`,
  carousel: `version: "1.0"
meta:
  slug: "social-carousel-demo"
  title: "Rust Async Pitfall in 3 Slides"
  watermark: "@codecard · 3:4 Carousel"
canvas:
  preset: "social-3x4"
  transparent: false
  backdrop: "midnight"
theme:
  preset: "tokyo-night"
  chrome: "macos"
card:
  kind: "sequence"
  filename: "src/worker.rs"
  language: "rust"
  progress_badge: true
  steps:
    - id: "cover"
      duration_ms: 2400
      cover:
        eyebrow: "RUST ASYNC · #01"
        title: "Why std::sync::Mutex Breaks tokio::spawn"
        subtitle: "Drop the lock guard before .await in 3 lines"
        tags: ["Rust", "Tokio", "Concurrency"]
        tone: "accent"
    - id: "fix"
      duration_ms: 3000
      transition: "fade"
      transition_ms: 450
      title: "Fix · Scope lock & snapshot"
      code: |
        async fn push(st: &State, v: u64) {
          let snap = {
            let mut g = st.cnt.lock().unwrap();
            *g += v;
            *g
          };
          st.tx.send(snap).await.ok();
        }
      focus:
        mode: "spotlight"
        items:
          - target: { range: { start_match: "let snap = {", end_match: "};" } }
            tone: "success"
            badge: "✓"
            label: "Guard drops cleanly before .await"
`,
  trace: `version: "1.0"
meta:
  slug: "algorithm-value-lens"
  title: "Sliding Window · Array & Value Lenses"
  badges:
    - { text: "Time O(n)", tone: "success" }
    - { text: "Space O(1)", tone: "info" }
canvas:
  preset: "ppt-16x9"
  transparent: true
theme:
  preset: "tokyo-night"
  chrome: "macos"
card:
  kind: "sequence"
  filename: "src/window.rs"
  language: "rust"
  progress_badge: true
  steps:
    - id: "expand"
      duration_ms: 2600
      title: "Step 1 · Expand right pointer"
      code: |
        pub fn max_win(nums: &[i32], limit: i32) -> usize {
          let (mut l, mut sum, mut best) = (0, 0, 0);
          for r in 0..nums.len() {
            sum += nums[r];
            while sum > limit {
              sum -= nums[l];
              l += 1;
            }
            best = best.max(r - l + 1);
          }
          best
        }
      cursor: { match: "sum += nums[r];" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "sum += nums[r];" }
            tone: "warning"
      values:
        - target: { match: "sum += nums[r];" }
          text: "sum = 8 (> 7)"
          tone: "warning"
          changed: true
      visual:
        placement: "auto"
        title: "Window State"
        note: "Window sum 8 > 7 -> shrink from left"
        items:
          - kind: "array"
            label: "nums"
            values: ["2", "3", "1", "2", "4"]
            pointers:
              - { name: "L", index: 0, tone: "info" }
              - { name: "R", index: 3, tone: "accent" }
            ranges:
              - { start: 0, end: 3, label: "sum = 8", tone: "warning" }
            highlights:
              - { index: 3, tone: "warning", changed: true }
    - id: "shrink"
      duration_ms: 2800
      transition: "magic-move"
      transition_ms: 550
      title: "Step 2 · Shrink left pointer"
      cursor: { match: "l += 1;" }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "sum -= nums[l];" }
            tone: "success"
      values:
        - target: { match: "sum -= nums[l];" }
          text: "sum: 8 -> 6"
          tone: "success"
          changed: true
        - target: { match: "l += 1;" }
          text: "l: 0 -> 1"
          tone: "accent"
          changed: true
      visual:
        placement: "auto"
        title: "Window State"
        note: "Invariant restored: window sum 6 <= 7"
        items:
          - kind: "array"
            label: "nums"
            values: ["2", "3", "1", "2", "4"]
            pointers:
              - { name: "L", index: 1, tone: "info" }
              - { name: "R", index: 3, tone: "accent" }
            ranges:
              - { start: 1, end: 3, label: "sum = 6", tone: "success" }
            highlights:
              - { index: 0, dimmed: true }
`,
  tabs: `version: "1.0"
meta:
  slug: "multi-tab-demo"
  title: "Multi-File IDE Tabs · Rust -> TypeScript"
canvas:
  preset: "ppt-16x9"
  transparent: true
theme:
  preset: "dracula"
  chrome: "tabs"
card:
  kind: "sequence"
  filename: "src/schema.rs"
  language: "rust"
  progress_badge: true
  steps:
    - id: "rust"
      duration_ms: 2600
      filename: "src/schema.rs"
      language: "rust"
      code: |
        #[derive(Serialize)]
        pub struct OrderStatus {
          pub order_id: String,
          pub state: &'static str,
        }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "pub struct OrderStatus" }
            tone: "accent"
    - id: "ts"
      duration_ms: 2600
      transition: "magic-move"
      transition_ms: 550
      filename: "web/client.ts"
      language: "typescript"
      code: |
        export async function fetchOrder(id: string): Promise<OrderStatus> {
          const res = await fetch(\`/api/orders/\${id}\`);
          return res.json();
        }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "await fetch" }
            tone: "info"
`,
  diff: `version: "1.0"
meta:
  slug: "auth-constant-time"
  title: "Constant-Time Signature Verification"
canvas:
  preset: "ppt-16x9"
  transparent: true
theme:
  preset: "catppuccin-mocha"
card:
  kind: "diff"
  filename: "src/auth.rs"
  language: "rust"
  before: |
    pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
      sig == expected
    }
  after: |
    use subtle::ConstantTimeEq;

    pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
      bool::from(sig.ct_eq(expected))
    }
`,
  sequence: `version: "1.0"
meta:
  slug: "magic-move-demo"
  title: "Magic Move Code Evolution"
canvas:
  preset: "video-16x9"
  transparent: true
theme:
  preset: "tokyo-night"
card:
  kind: "sequence"
  filename: "src/auth.rs"
  language: "rust"
  fps: 30
  steps:
    - id: "before"
      duration_ms: 2500
      title: "Vulnerable equality"
      code: |
        pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
          sig == expected
        }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "sig == expected" }
            tone: "danger"
    - id: "after"
      duration_ms: 2500
      transition: "magic-move"
      transition_ms: 700
      title: "Constant-time comparison"
      code: |
        use subtle::ConstantTimeEq;

        pub fn verify(sig: &[u8], expected: &[u8]) -> bool {
          bool::from(sig.ct_eq(expected))
        }
      focus:
        mode: "spotlight"
        items:
          - target: { match: "ct_eq" }
            tone: "success"
`,
};

const SAMPLE_TRACE_JSONL = `{"kind":"meta","slug":"heap-trace-demo","title":"Min-Heap Sift-Up · Compiled from trace.jsonl","subtitle":"Browser-side deterministic trace compiler (zero backend)","filename":"heap.py","language":"python","badges":[{"text":"Push O(log n)","tone":"success"},{"text":"Trace Compiler","tone":"accent"}],"preset":"ppt-16x9","theme":"tokyo-night","backdrop":"midnight","code":"def sift_up(heap, i):\\n  while i > 0:\\n    p = (i - 1) // 2\\n    if heap[i] >= heap[p]:\\n      break\\n    heap[i], heap[p] = heap[p], heap[i]\\n    i = p\\n"}
{"id":"s1","line":4,"title":"Step 1 · Compare heap[3]=1 with parent heap[1]=5","note":"1 < 5 violates min-heap -> swap","vars":{"i":3,"p":1},"visual":[{"kind":"tree","label":"heap","nodes":[2,5,4,1,7,8],"show_indices":true,"pointers":[{"name":"p","index":1,"tone":"info"},{"name":"i","index":3,"tone":"accent"}],"active_edges":[3]}]}
{"id":"s2","line":6,"title":"Step 2 · Swap slots 3 & 1 -> auto-diff marks changed nodes","note":"1 rises to slot 1 -> compare with root 2","vars":{"i":1,"p":0},"visual":[{"kind":"tree","label":"heap","nodes":[2,1,4,5,7,8],"show_indices":true,"pointers":[{"name":"p","index":0,"tone":"info"},{"name":"i","index":1,"tone":"accent"}],"active_edges":[1]}]}
{"id":"s3","line":2,"title":"Step 3 · Swap slots 1 & 0 -> root reached","note":"Min-heap invariant restored!","vars":{"i":0},"visual":[{"kind":"tree","label":"heap","nodes":[1,2,4,5,7,8],"show_indices":true,"pointers":[{"name":"i","index":0,"tone":"success"}],"active_edges":[1],"tone":"success"}]}
`;

const irInput = document.getElementById("ir-input");
const tabIrBtn = document.getElementById("tab-ir");
const tabTraceBtn = document.getElementById("tab-trace");
const tracePanel = document.getElementById("trace-panel");
const traceInput = document.getElementById("trace-input");
const traceSource = document.getElementById("trace-source");
const traceDedup = document.getElementById("trace-dedup");
const traceCover = document.getElementById("trace-cover");
const compileTraceBtn = document.getElementById("compile-trace");
const showcaseLink = document.getElementById("showcase-link");
const sampleSelect = document.getElementById("sample-select");
const themeSelect = document.getElementById("theme-select");
const backdropSelect = document.getElementById("backdrop-select");
const svgStage = document.getElementById("svg-stage");
const lintBar = document.getElementById("lint-bar");
const diagList = document.getElementById("diag-list");
const verifyRenderBtn = document.getElementById("btn-verify-render");
const fixIrBtn = document.getElementById("btn-fix-ir");
const engineMeta = document.getElementById("engine-meta");
const timelineBar = document.getElementById("timeline-bar");
const timelineSlider = document.getElementById("timeline-slider");
const timelineReadout = document.getElementById("timeline-readout");
const stepPrevBtn = document.getElementById("step-prev");
const stepPlayBtn = document.getElementById("step-play");
const stepNextBtn = document.getElementById("step-next");
const stepSpeedSel = document.getElementById("step-speed");
const stepCounterEl = document.getElementById("step-counter");
const shareLinkBtn = document.getElementById("share-link");
const downloadPngBtn = document.getElementById("download-png");
const downloadBtn = document.getElementById("download-svg");
const downloadHtmlBtn = document.getElementById("download-html");
const downloadAnimBtn = document.getElementById("download-anim-svg");

let latestSvg = "";
let latestWidth = 1280;
let latestHeight = 720;
let currentStep = 0;
let totalSteps = 1;
let totalDurationMs = 0;
let isPlaying = false;
let playTimer = null;
let playSpeed = 1.0;

function bytesToBase64Url(bytes) {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 1) {
    bin += String.fromCharCode(bytes[i]);
  }
  return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
}

function base64UrlToBytes(b64) {
  const padded = b64.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((b64.length + 3) % 4);
  const bin = atob(padded);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

async function encodeShareHash(text) {
  const raw = new TextEncoder().encode(text);
  if (typeof CompressionStream === "function") {
    try {
      const cs = new CompressionStream("deflate-raw");
      const writer = cs.writable.getWriter();
      writer.write(raw);
      writer.close();
      const buf = new Uint8Array(await new Response(cs.readable).arrayBuffer());
      return `#ir=z.${bytesToBase64Url(buf)}`;
    } catch (_) {
      // Fallback to raw base64url below.
    }
  }
  return `#ir=r.${bytesToBase64Url(raw)}`;
}

async function decodeShareHash(hash) {
  if (!hash || !hash.startsWith("#ir=")) return null;
  const payload = hash.slice(4);
  if (payload.startsWith("z.") && typeof DecompressionStream === "function") {
    try {
      const bytes = base64UrlToBytes(payload.slice(2));
      const ds = new DecompressionStream("deflate-raw");
      const writer = ds.writable.getWriter();
      writer.write(bytes);
      writer.close();
      const buf = await new Response(ds.readable).arrayBuffer();
      return new TextDecoder().decode(buf);
    } catch (_) {
      return null;
    }
  }
  if (payload.startsWith("r.")) {
    try {
      return new TextDecoder().decode(base64UrlToBytes(payload.slice(2)));
    } catch (_) {
      return null;
    }
  }
  return null;
}

function setEditorMode(mode) {
  const isTrace = mode === "trace";
  if (irInput) irInput.hidden = isTrace;
  if (tracePanel) tracePanel.hidden = !isTrace;
  if (tabIrBtn) {
    tabIrBtn.classList.toggle("is-active", !isTrace);
    tabIrBtn.setAttribute("aria-selected", String(!isTrace));
  }
  if (tabTraceBtn) {
    tabTraceBtn.classList.toggle("is-active", isTrace);
    tabTraceBtn.setAttribute("aria-selected", String(isTrace));
  }
}

function stopPlayback() {
  isPlaying = false;
  if (playTimer !== null) {
    window.clearInterval(playTimer);
    playTimer = null;
  }
  if (stepPlayBtn) stepPlayBtn.textContent = "▶ Play";
}

function updateStepButtons() {
  if (stepCounterEl) stepCounterEl.textContent = `Step ${currentStep + 1} / ${totalSteps}`;
  if (stepPrevBtn) stepPrevBtn.disabled = currentStep <= 0;
  if (stepNextBtn) stepNextBtn.disabled = currentStep >= totalSteps - 1;
}

function formatMs(ms) {
  return `${(ms / 1000).toFixed(2)}s`;
}

function patchIrField(source, section, key, valueOrNull) {
  const trimmed = source.trimStart();
  if (trimmed.startsWith("{")) {
    try {
      const parsed = JSON.parse(source);
      if (!parsed[section] || typeof parsed[section] !== "object") {
        parsed[section] = {};
      }
      if (valueOrNull === null) {
        delete parsed[section][key];
      } else {
        parsed[section][key] = valueOrNull;
      }
      return JSON.stringify(parsed, null, 2);
    } catch {
      return source;
    }
  }

  const lines = source.split("\n");
  const secHeader = `${section}:`;
  let secIdx = lines.findIndex((l) => l.trim() === secHeader && !l.startsWith(" "));
  if (secIdx === -1) {
    if (valueOrNull === null) return source;
    return `${source.trimEnd()}\n${secHeader}\n  ${key}: "${valueOrNull}"\n`;
  }
  let endIdx = lines.length;
  for (let i = secIdx + 1; i < lines.length; i += 1) {
    if (lines[i].length > 0 && !lines[i].startsWith(" ") && !lines[i].startsWith("#")) {
      endIdx = i;
      break;
    }
  }
  const keyPrefix = `  ${key}:`;
  const existingIdx = lines.findIndex(
    (l, idx) => idx > secIdx && idx < endIdx && l.startsWith(keyPrefix),
  );
  if (valueOrNull === null) {
    if (existingIdx !== -1) lines.splice(existingIdx, 1);
  } else if (existingIdx !== -1) {
    lines[existingIdx] = `  ${key}: "${valueOrNull}"`;
  } else {
    lines.splice(secIdx + 1, 0, `  ${key}: "${valueOrNull}"`);
  }
  return lines.join("\n");
}

async function main() {
  const engine = await loadCodeCardWasm("./pkg/codecard_core.wasm");
  const info = engine.engineInfo();
  const themeCount = Array.isArray(info.themes) ? info.themes.length : 20;
  const backdropCount = Array.isArray(info.backdrops) ? info.backdrops.length : 10;
  engineMeta.textContent = `v${info.version} · ${themeCount} themes · ${backdropCount} backdrops · ${info.syntax_count} langs`;

  if (themeSelect && Array.isArray(info.themes)) {
    const darkGroup = document.createElement("optgroup");
    darkGroup.label = "Dark Themes";
    const lightGroup = document.createElement("optgroup");
    lightGroup.label = "Light Themes";
    for (const t of info.themes) {
      const opt = document.createElement("option");
      opt.value = t.id;
      opt.textContent = t.label;
      (t.category === "light" ? lightGroup : darkGroup).appendChild(opt);
    }
    themeSelect.appendChild(darkGroup);
    themeSelect.appendChild(lightGroup);
    themeSelect.value = "tokyo-night";
  }

  if (backdropSelect && Array.isArray(info.backdrops)) {
    const noneOpt = document.createElement("option");
    noneOpt.value = "";
    noneOpt.textContent = "Backdrop: None";
    backdropSelect.appendChild(noneOpt);
    for (const b of info.backdrops) {
      const opt = document.createElement("option");
      opt.value = b.id;
      opt.textContent = `Backdrop: ${b.label}`;
      backdropSelect.appendChild(opt);
    }
  }

  function jumpEditorToLine(lineNo) {
    if (!irInput || !Number.isFinite(lineNo) || lineNo < 1) return;
    setEditorMode("ir");
    const lines = irInput.value.split("\n");
    const clamped = Math.min(lines.length, Math.max(1, Math.floor(lineNo)));
    let offset = 0;
    for (let idx = 0; idx < clamped - 1; idx += 1) {
      offset += lines[idx].length + 1;
    }
    const lineLen = (lines[clamped - 1] || "").length;
    irInput.focus();
    irInput.setSelectionRange(offset, offset + lineLen);
    const approxLineHeight = 18.6;
    irInput.scrollTop = Math.max(0, (clamped - 3) * approxLineHeight);
  }

  function renderValidatorPanel(report, dimsText, prefixNote = "") {
    if (!lintBar) return;
    const diags = report && Array.isArray(report.diagnostics) ? report.diagnostics : [];
    const errCount = report ? Number(report.error_count) || 0 : 0;
    const warnCount = report ? Number(report.warning_count) || 0 : 0;
    const statusText =
      errCount === 0 && warnCount === 0
        ? "✓ Strict Pass (0 errors, 0 warnings)"
        : `✗ ${errCount} error(s), ${warnCount} warning(s)`;
    const parts = [prefixNote, statusText, dimsText].filter(Boolean);
    lintBar.textContent = parts.join(" · ");
    lintBar.classList.toggle("is-ok", errCount === 0 && warnCount === 0);
    lintBar.classList.toggle("is-warn", errCount === 0 && warnCount > 0);
    lintBar.classList.toggle("is-error", errCount > 0);

    if (!diagList) return;
    diagList.textContent = "";
    if (diags.length === 0) {
      diagList.hidden = true;
      return;
    }
    diagList.hidden = false;
    for (const d of diags) {
      const isErr = d.severity === "error";
      const item = document.createElement("div");
      item.className = `pg-diag-item ${isErr ? "is-error" : "is-warning"}`;

      const top = document.createElement("div");
      top.className = "pg-diag-top";

      const sev = document.createElement("span");
      sev.className = `pg-diag-sev ${isErr ? "is-error" : "is-warning"}`;
      sev.textContent = isErr ? "ERR" : "WARN";
      top.appendChild(sev);

      const code = document.createElement("span");
      code.className = "pg-diag-code";
      code.textContent = d.code || "DIAGNOSTIC";
      top.appendChild(code);

      if (Number.isFinite(d.line) && d.line >= 1) {
        const lineBtn = document.createElement("button");
        lineBtn.type = "button";
        lineBtn.className = "pg-diag-line";
        lineBtn.textContent = `L${d.line}${Number.isFinite(d.column) ? `:${d.column}` : ""}`;
        lineBtn.title = `Jump editor to line ${d.line}`;
        lineBtn.addEventListener("click", () => jumpEditorToLine(d.line));
        top.appendChild(lineBtn);
      } else if (d.path) {
        const pathSpan = document.createElement("span");
        pathSpan.className = "pg-meta";
        pathSpan.textContent = d.path;
        top.appendChild(pathSpan);
      }

      if (d.fixable) {
        const fixTag = document.createElement("span");
        fixTag.className = "pg-diag-fixable";
        fixTag.textContent = "auto-fixable";
        top.appendChild(fixTag);
      }

      item.appendChild(top);

      const msg = document.createElement("div");
      msg.className = "pg-diag-msg";
      msg.textContent = d.message || "";
      item.appendChild(msg);

      if (d.suggestion) {
        const hint = document.createElement("div");
        hint.className = "pg-diag-hint";
        hint.textContent = `Fix: ${d.suggestion}`;
        item.appendChild(hint);
      }
      diagList.appendChild(item);
    }
  }

  function renderCurrent(stepIdx = 0, prefixNote = "") {
    const res = engine.renderSvg(irInput.value, stepIdx);
    if (!res.ok) {
      const rep = res.report || {
        error_count: 1,
        warning_count: 0,
        diagnostics: [{ severity: "error", code: "IR_PARSE_ERROR", message: res.error || "Parse error" }],
      };
      renderValidatorPanel(rep, "", prefixNote);
      return;
    }
    latestSvg = res.svg;
    latestWidth = Number(res.width) || 1280;
    latestHeight = Number(res.height) || 720;
    svgStage.innerHTML = res.svg;
    const dims = `${Math.round(res.width)}×${Math.round(res.height)}px`;
    renderValidatorPanel(res.report, dims, prefixNote);

    totalSteps = Math.max(1, Number(res.step_count) || 1);
    currentStep = Math.max(0, Math.min(totalSteps - 1, Number(res.step_index) || 0));
    totalDurationMs = Number(res.total_duration_ms) || 0;
    updateStepButtons();

    if (totalSteps > 1 && totalDurationMs > 0) {
      timelineBar.hidden = false;
      if (downloadAnimBtn) downloadAnimBtn.hidden = false;
      timelineSlider.max = String(totalDurationMs);
      const approxMs = Math.round((currentStep / Math.max(1, totalSteps - 1)) * totalDurationMs);
      timelineSlider.value = String(approxMs);
      timelineReadout.textContent = `${formatMs(approxMs)} / ${formatMs(totalDurationMs)}`;
    } else {
      stopPlayback();
      timelineBar.hidden = true;
      if (downloadAnimBtn) downloadAnimBtn.hidden = true;
    }
  }

  if (traceInput) traceInput.value = SAMPLE_TRACE_JSONL;

  if (showcaseLink && document.documentElement.dataset.hasShowcase === "true") {
    showcaseLink.hidden = false;
  }

  const sharedIr = await decodeShareHash(window.location.hash);
  if (sharedIr) {
    irInput.value = sharedIr;
  } else {
    const hashSample = window.location.hash.startsWith("#sample=")
      ? window.location.hash.slice(8)
      : "heap";
    const initialKey = SAMPLES[hashSample] ? hashSample : "heap";
    irInput.value = SAMPLES[initialKey];
    if (sampleSelect) sampleSelect.value = initialKey;
    if (backdropSelect) {
      backdropSelect.value =
        initialKey === "heap" ? "midnight" : initialKey === "dijkstra" ? "ocean" : "";
    }
  }
  renderCurrent(0);

  if (tabIrBtn) tabIrBtn.addEventListener("click", () => setEditorMode("ir"));
  if (tabTraceBtn) tabTraceBtn.addEventListener("click", () => setEditorMode("trace"));

  if (compileTraceBtn && traceInput) {
    compileTraceBtn.addEventListener("click", () => {
      stopPlayback();
      const res = engine.compileTraceJsonl(traceInput.value, {
        source_code: traceSource ? traceSource.value : "",
        dedup: traceDedup ? traceDedup.checked : true,
        with_cover: traceCover ? traceCover.checked : false,
      });
      if (!res.ok) {
        lintBar.textContent = `Trace compile error: ${res.error}`;
        lintBar.classList.add("is-error");
        return;
      }
      let displayIr = res.ir;
      if (res.format === "json") {
        try {
          displayIr = JSON.stringify(JSON.parse(res.ir), null, 2);
        } catch (_) {}
      }
      irInput.value = displayIr;
      setEditorMode("ir");
      const st = res.stats || {};
      renderCurrent(
        0,
        `Compiled ${st.emitted_steps || 1} step(s) (${st.auto_changed_cells || 0} mutations, ${st.semantic_anchors || 0} anchors)`,
      );
    });
  }

  if (verifyRenderBtn) {
    verifyRenderBtn.addEventListener("click", () => {
      const rep = engine.validateIr(irInput.value);
      renderValidatorPanel(rep, `${Math.round(latestWidth)}×${Math.round(latestHeight)}px`, "Full 24-gate + SVG audit");
    });
  }

  if (fixIrBtn) {
    fixIrBtn.addEventListener("click", () => {
      stopPlayback();
      const res = engine.fixIr(irInput.value);
      const actions = Array.isArray(res.actions) ? res.actions : [];
      if (typeof res.fixed_source === "string" && res.changed) {
        irInput.value = res.fixed_source;
      }
      const note =
        actions.length > 0
          ? `Applied ${actions.length} safe fix(es)`
          : "No auto-fixable issues";
      renderCurrent(currentStep, note);
    });
  }

  irInput.addEventListener("input", () => {
    stopPlayback();
    renderCurrent(currentStep);
  });
  sampleSelect.addEventListener("change", () => {
    stopPlayback();
    if (SAMPLES[sampleSelect.value]) {
      setEditorMode("ir");
      irInput.value = SAMPLES[sampleSelect.value];
      if (themeSelect) {
        themeSelect.value =
          sampleSelect.value === "social" || sampleSelect.value === "knapsack"
            ? "dracula"
            : sampleSelect.value === "dijkstra" || sampleSelect.value === "diff"
              ? "catppuccin-mocha"
              : "tokyo-night";
      }
      if (backdropSelect) {
        backdropSelect.value =
          sampleSelect.value === "heap" || sampleSelect.value === "carousel"
            ? "midnight"
            : sampleSelect.value === "bsearch" || sampleSelect.value === "dijkstra"
              ? "ocean"
              : sampleSelect.value === "knapsack"
                ? "slate"
                : sampleSelect.value === "social"
                  ? "sunset"
                  : "";
      }
      renderCurrent(0);
    }
  });

  if (themeSelect) {
    themeSelect.addEventListener("change", () => {
      irInput.value = patchIrField(irInput.value, "theme", "preset", themeSelect.value);
      renderCurrent(currentStep);
    });
  }

  if (backdropSelect) {
    backdropSelect.addEventListener("change", () => {
      const next = backdropSelect.value === "" ? null : backdropSelect.value;
      irInput.value = patchIrField(irInput.value, "canvas", "backdrop", next);
      renderCurrent(currentStep);
    });
  }

  if (stepPrevBtn) {
    stepPrevBtn.addEventListener("click", () => {
      stopPlayback();
      if (currentStep > 0) renderCurrent(currentStep - 1);
    });
  }

  if (stepNextBtn) {
    stepNextBtn.addEventListener("click", () => {
      stopPlayback();
      if (currentStep + 1 < totalSteps) renderCurrent(currentStep + 1);
    });
  }

  if (stepSpeedSel) {
    stepSpeedSel.addEventListener("change", () => {
      const v = parseFloat(stepSpeedSel.value);
      if (Number.isFinite(v) && v > 0) playSpeed = v;
    });
  }

  if (stepPlayBtn) {
    stepPlayBtn.addEventListener("click", () => {
      if (totalSteps <= 1 || totalDurationMs <= 0) return;
      if (isPlaying) {
        stopPlayback();
        return;
      }
      isPlaying = true;
      stepPlayBtn.textContent = "⏸ Pause";
      let t = Number(timelineSlider.value) || 0;
      if (t >= totalDurationMs) t = 0;
      playTimer = window.setInterval(() => {
        t += Math.round(50 * playSpeed);
        if (t >= totalDurationMs) {
          t = totalDurationMs;
          stopPlayback();
        }
        timelineSlider.value = String(t);
        const frame = engine.renderSequenceFrame(irInput.value, t);
        if (frame.ok) {
          latestSvg = frame.svg;
          svgStage.innerHTML = frame.svg;
          timelineReadout.textContent = `${formatMs(t)} / ${formatMs(frame.total_duration_ms)}`;
          currentStep = Math.min(
            totalSteps - 1,
            Math.floor((t / Math.max(1, totalDurationMs)) * totalSteps),
          );
          updateStepButtons();
        }
      }, 50);
    });
  }

  timelineSlider.addEventListener("input", () => {
    stopPlayback();
    const t = Number(timelineSlider.value) || 0;
    const frame = engine.renderSequenceFrame(irInput.value, t);
    if (frame.ok) {
      latestSvg = frame.svg;
      svgStage.innerHTML = frame.svg;
      timelineReadout.textContent = `${formatMs(t)} / ${formatMs(frame.total_duration_ms)}`;
      currentStep = Math.min(
        totalSteps - 1,
        Math.floor((t / Math.max(1, frame.total_duration_ms || 1)) * totalSteps),
      );
      updateStepButtons();
    }
  });

  if (shareLinkBtn) {
    shareLinkBtn.addEventListener("click", async () => {
      const hash = await encodeShareHash(irInput.value);
      window.history.replaceState(null, "", hash);
      const url = window.location.href;
      try {
        await navigator.clipboard.writeText(url);
        shareLinkBtn.textContent = "Copied!";
        window.setTimeout(() => {
          shareLinkBtn.textContent = "Share URL";
        }, 1600);
      } catch (_) {
        lintBar.textContent = `Share URL updated in address bar (${url.length} chars)`;
      }
    });
  }

  if (downloadPngBtn) {
    downloadPngBtn.addEventListener("click", () => {
      if (!latestSvg) return;
      const scale = 2;
      const w = Math.max(1, Math.round(latestWidth * scale));
      const h = Math.max(1, Math.round(latestHeight * scale));
      const svgBlob = new Blob([latestSvg], { type: "image/svg+xml;charset=utf-8" });
      const svgUrl = URL.createObjectURL(svgBlob);
      const img = new Image();
      img.onload = () => {
        const canvas = document.createElement("canvas");
        canvas.width = w;
        canvas.height = h;
        const ctx = canvas.getContext("2d");
        if (ctx) {
          ctx.drawImage(img, 0, 0, w, h);
          canvas.toBlob((pngBlob) => {
            URL.revokeObjectURL(svgUrl);
            if (!pngBlob) return;
            const pngUrl = URL.createObjectURL(pngBlob);
            const a = document.createElement("a");
            a.href = pngUrl;
            a.download = "codecard@2x.png";
            a.click();
            URL.revokeObjectURL(pngUrl);
          }, "image/png");
        } else {
          URL.revokeObjectURL(svgUrl);
        }
      };
      img.onerror = () => {
        URL.revokeObjectURL(svgUrl);
        lintBar.textContent = "PNG rasterization failed in browser canvas";
        lintBar.classList.add("is-error");
      };
      img.src = svgUrl;
    });
  }

  downloadBtn.addEventListener("click", () => {
    if (!latestSvg) return;
    const blob = new Blob([latestSvg], { type: "image/svg+xml;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = "codecard.svg";
    a.click();
    URL.revokeObjectURL(url);
  });

  if (downloadHtmlBtn) {
    downloadHtmlBtn.addEventListener("click", () => {
      const res = engine.exportHtmlPlayer(irInput.value, false);
      if (!res.ok || !res.html) return;
      const blob = new Blob([res.html], { type: "text/html;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `${res.slug || "codecard"}.html`;
      a.click();
      URL.revokeObjectURL(url);
    });
  }

  if (downloadAnimBtn) {
    downloadAnimBtn.addEventListener("click", () => {
      const anim = engine.exportAnimatedSvg(irInput.value);
      if (!anim.ok || !anim.svg) return;
      const blob = new Blob([anim.svg], { type: "image/svg+xml;charset=utf-8" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = "codecard-animated.svg";
      a.click();
      URL.revokeObjectURL(url);
    });
  }
}

main();
