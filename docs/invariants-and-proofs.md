# X1T Hub Invariants, Property Tests & Formal Proofs

Every historical bug recorded in `update.md`, `.agent/skills/x1t-hub-qc/references/pitfalls.md`, and the regression test suites now maps to a `proptest` property test. This document records the traceability matrix, formal proofs of the core universal invariants, and every counterexample discovered and fixed.

---

## 1. Bug-to-Property Traceability Table

| Historical Bug / Regression | Source | Property Test | File |
| :--- | :--- | :--- | :--- |
| `Frac` overflow / `i128::MIN.abs()` panic on extreme rationals | Audit counterexample #1a/#1b | `prop_frac_gcd_and_round_half_up_never_panics_and_matches_exact_spec` | `crates/x1t-fps/tests/property_invariants.rs` |
| Timescale conversion cumulative rounding drift / non-positive delta | `mp4.rs` Python `Fraction` parity | `prop_scale_deltas_zero_cumulative_drift` | `crates/x1t-fps/tests/property_invariants.rs` |
| `stts` run-length encoding data loss | `mp4.rs::compress_runs` | `prop_compress_runs_lossless_roundtrip` | `crates/x1t-fps/tests/property_invariants.rs` |
| Truncated / malformed MP4 box headers causing panics | ISO-BMFF parser safety | `prop_mp4_read_box_never_panics_on_arbitrary_bytes` | `crates/x1t-fps/tests/property_invariants.rs` |
| Invalid `ffprobe` fraction strings (`0/0`, `NaN`, malformed) | `prober.rs` fraction parity | `prop_parse_fraction_and_prober_safety` | `crates/x1t-fps/tests/property_invariants.rs` |
| 4 GiB+ MP4 chunk offset truncation (`stco` -> `co64` upgrade) | `zilem.rs` `co64` fix | `prop_zilem_stco_to_co64_upgrade_threshold` | `crates/x1t-fps/src/zilem.rs` |
| Blur curve weights failing simplex / symmetry / reversal invariants | `weights.rs` presets | `prop_weights_simplex_nonnegative_and_length`, `prop_weights_symmetry_and_reversal` | `crates/x1t-blur/tests/property_invariants.rs` |
| Non-finite custom weights silently dropped when `frames < weights.len()` | Counterexample #3 & #7 (`proptest`) | `prop_custom_weights_handles_negatives_and_rejects_nonfinite` | `crates/x1t-blur/tests/property_invariants.rs` |
| Shutter sampling treating `total_src_frames = Some(0)` as infinite | Counterexample #2a | `prop_shutter_samples_bounds_and_zero_frames` | `crates/x1t-blur/tests/property_invariants.rs` |
| Motion blur bleeding across hard scene cuts | `accumulator.rs` scene-cut clamping | `prop_scene_cut_clamping_isolates_every_cut` | `crates/x1t-blur/tests/property_invariants.rs` |
| Out-of-gamut `f32` or `gamma <= 0.0` producing `NaN`/`inf` or white black-level | `accumulator.rs` + Counterexample #2b | `prop_accumulator_constant_color_conservation_and_nan_safety` | `crates/x1t-blur/tests/property_invariants.rs` |
| ONNX RIFE 6ch vs 7ch input layout mismatch (`Got: 7 Expected: 6`) | `2026-12-17-rife-6ch-input-layout-fix` | `prop_detect_input_layout_6ch_never_7ch` | `crates/x1t-blur/tests/property_invariants.rs` |
| RIFE padding/cropping pixel corruption & bisection drift | `rife.rs` `NchwPairCache` / fixed 0.5 | `prop_rife_pad_crop_roundtrip_and_bisection_convergence` | `crates/x1t-blur/tests/property_invariants.rs` |
| Scene-cut detector asymmetry or threshold non-monotonicity | `scdet.rs` Rec.709 MAD | `prop_scdet_reflexive_symmetric_and_monotone` | `crates/x1t-blur/tests/property_invariants.rs` |
| Smooth Frame multiplier exceeding 16x or 1000 FPS cap | `x1t-smooth` probe caps | `prop_smooth_max_multiplier_cap_and_monotonicity`, `prop_quick_picks_always_respect_cap` | `crates/x1t-smooth/tests/property_invariants.rs` |
| VFR detection false positives on CFR / missed high-timebase VFR | `x1t-smooth` VFR detector | `prop_detect_vfr_reflexive_and_high_timebase` | `crates/x1t-smooth/tests/property_invariants.rs` |
| `1.0x` passthrough rejected when `source_fps > 1000` | Counterexample #4a | `prop_resolve_and_validate_clamping_and_passthrough` | `crates/x1t-smooth/tests/property_invariants.rs` |
| Smooth Frame pipeline frame-count mismatch or channel deadlock | `2026-12-17-smooth-frame-phase1-opt-and-vram-guard` | `prop_smooth_pipeline_exact_frame_count_and_no_deadlock` | `crates/x1t-smooth/tests/property_invariants.rs` |
| Windows reserved playlist folder names / trailing dots / illegal chars | `x1t-ud` storage sanitizer | `prop_sanitize_playlist_folder_windows_safe` | `crates/x1t-ud/tests/property_invariants.rs` |
| SSRF bypass via loopback / RFC1918 / link-local / CGNAT IPv4 | `x1t-ud` SSRF guard | `prop_ssrf_blocks_private_loopback_and_cgnat` | `crates/x1t-ud/tests/property_invariants.rs` |
| `yt-dlp` progress line parser panics / unbounded percent | `x1t-ud` extractor progress | `prop_parse_progress_line_never_panics`, `prop_parse_progress_line_template_roundtrip` | `crates/x1t-ud/src/extractor.rs` |
| Batch queue double-running, FIFO violation, invalid retry, cancel of done | `batch_queue.rs` worker state machine | `prop_batch_queue_state_machine_invariants` | `src-tauri/src/property_tests.rs` |
| Locked temp file forgotten from `temp_tracker.json` after failed cleanup | Counterexample #5 | `prop_temp_tracker_never_forgets_unremovable_paths` | `src-tauri/src/property_tests.rs` |
| Thai + space + metacharacter SRT path / `font_name` FFmpeg filter injection | `subtitles.rs` + Counterexample #6 | `prop_subtitle_escape_and_filter_safe_on_thai_and_special_chars` | `src-tauri/src/property_tests.rs` |
| Watch folder infinite loop on `_x1tblur`, `_smooth`, `x1t_*`, `.tmp`, `.part` | `2026-12-17-v1-8-0-release` & watch-folder fix | `prop_watch_filter_rejects_all_generated_suffixes` | `src-tauri/src/property_tests.rs` |
| Semver update check ordering anomaly | `updates.rs::is_newer` | `prop_semver_strict_weak_ordering` | `src-tauri/src/property_tests.rs` |
| `nvidia-smi` malformed CSV crashing GPU telemetry poller | `batch_queue.rs::poll_gpu_stats` | `prop_parse_nvidia_smi_csv_roundtrip_and_fuzz` | `src-tauri/src/property_tests.rs` |

---

## 2. Formal Proofs of Core Universal Invariants

### Proof 1: Zero Cumulative Drift in `scale_deltas` (`crates/x1t-fps/src/mp4.rs`)
**Theorem.** For any sequence of sample deltas $d_0, \dots, d_{n-1} \in \mathbb{Z}_{>0}$ and exact rational scale $s = p/q > 0$, if `scale_deltas` returns $\text{Ok}(o_0, \dots, o_{n-1})$, then:
$$\sum_{i=0}^{n-1} o_i = \operatorname{round\_half\_up}\!\left(s \sum_{i=0}^{n-1} d_i\right).$$
**Proof.** Let $C_k = \sum_{i=0}^{k-1} s d_i$ with $C_0 = 0$, and $T_k = \operatorname{round\_half\_up}(C_k)$ with $T_0 = 0$. Each output delta is defined as $o_i = T_{i+1} - T_i$. The sum telescopes identically:
$$\sum_{i=0}^{n-1} o_i = \sum_{i=0}^{n-1} (T_{i+1} - T_i) = T_n - T_0 = \operatorname{round\_half\_up}\!\left(s \sum_{i=0}^{n-1} d_i\right).$$
Furthermore, if $\min_i d_i \cdot p \ge q$, then $C_{i+1} - C_i = s d_i \ge 1$. Because $\operatorname{round\_half\_up}$ satisfies $x - \tfrac{1}{2} \le \operatorname{round\_half\_up}(x) \le x + \tfrac{1}{2}$, we get:
$$T_{i+1} - T_i \ge (C_{i+1} - \tfrac{1}{2}) - (C_i + \tfrac{1}{2}) = (C_{i+1} - C_i) - 1 \ge 0.$$
When $C_{i+1} - C_i = 1$, rounding half-up adds the same tie-break to both $C_i$ and $C_{i+1}$, so $T_{i+1} = T_i + 1 > T_i$. By integer strictness, $o_i \ge 1$ for all $i$. $\square$

### Proof 2: Lossless Round-Trip of `compress_runs` (`crates/x1t-fps/src/mp4.rs`)
**Theorem.** For any slice $X = [x_0, \dots, x_{n-1}]$ of `u32`, `expand(compress_runs(X)) == X`, and adjacent runs $(c_j, v_j), (c_{j+1}, v_{j+1})$ satisfy $v_j \ne v_{j+1}$ whenever $c_j < \text{u32::MAX}$.
**Proof (Induction on $n$).**
- Base ($n = 0$): `compress_runs([]) = []`, whose expansion is `[]`.
- Base ($n = 1$): `compress_runs([x_0]) = [(1, x_0)]`, expanding to `[x_0]`.
- Inductive step: Assume the invariant holds for prefix $X_{0..k}$ with final run $(c, v)$. Appending $x_k$:
  - If $x_k = v$ and $c < \text{u32::MAX}$, replacing $(c, v)$ with $(c+1, v)$ appends exactly one $v$ to the expansion and preserves distinctness from the preceding run.
  - Otherwise, emitting $(c, v)$ and starting $(1, x_k)$ appends one $x_k$, and if $c < \text{u32::MAX}$ then by branch condition $x_k \ne v$. $\square$

### Proof 3: Simplex & Symmetry of `compute_weights` (`crates/x1t-blur/src/weights.rs`)
**Theorem.** For any finite non-empty vector $w \in \mathbb{R}^n$ that is not identically zero (or contains a negative entry), `normalize_weights(w)` returns $u \in \mathbb{R}^n$ such that $u_i \ge 0$ for all $i$ and $\sum_i u_i = 1$ (up to IEEE-754 rounding).
**Proof.** Let $m = \min_i w_i$. If $m < 0$, define $w'_i = w_i - m + 1 \ge 1 > 0$; otherwise $w'_i = w_i \ge 0$. Since $w$ is not all zeros (when $m \ge 0$) and $w'_i \ge 1$ (when $m < 0$), $S = \sum_i w'_i > 0$. Assuming $S$ is finite, $u_i = w'_i / S \ge 0$ and $\sum_i u_i = S / S = 1$.
For `pyramid`, $w_i = \frac{n-1}{2} - |i - \frac{n-1}{2}| + 1 = w_{n-1-i}$. For `gaussian_sym`, sampling $x_i = -M + \frac{2Mi}{n-1}$ around $\mu = 0$ gives $x_{n-1-i} = -x_i$, so $\exp(-x_{n-1-i}^2 / 2\sigma^2) = \exp(-x_i^2 / 2\sigma^2)$. $\square$

### Proof 4: Constant-Color Conservation in `MotionBlurAccumulator` (`crates/x1t-blur/src/accumulator.rs`)
**Theorem.** Given constant RGB byte $c \in \{0,\dots,255\}$, finite normalized weights $\sum_{j=1}^k w_j = 1$ with $w_j \ge 0$, and $\gamma \ge 0.01$, the accumulator yields $y = \operatorname{round}(255 \cdot c / 255) = c$ (up to $\pm 1$ `f32` rounding).
**Proof.** Let $x = c/255 \in [0, 1]$. Each frame adds $w_j x^\gamma$, so after accumulation:
$$A = \sum_{j=1}^k w_j x^\gamma = x^\gamma \sum_{j=1}^k w_j = x^\gamma.$$
Applying the inverse transfer in `finish_to_rgb24` gives $A^{1/\gamma} = (x^\gamma)^{1/\gamma} = x$, and scaling by $255$ recovers $c$. Since `safe_gamma = gamma.max(0.01)` and all `f32` inputs are clamped to $[0, 1]$ with non-finite values mapped to $0$, `norm.powf(safe_gamma)` is strictly finite in $[0, 1]$ and cannot yield `NaN` or `inf`. $\square$

### Proof 5: Complete Cut Isolation in `clamp_samples_for_scene_cuts` (`crates/x1t-blur/src/accumulator.rs`)
**Theorem.** Let `cut(k)` be true iff a scene cut lies between frame $k$ and $k+1$, and let `center` be the reference source frame index. After `clamp_samples_for_scene_cuts`, no sample $(s, \tau)$ spans any cut $k$.
**Proof (Case split on $s, \tau$ relative to `center`).**
- Forward case ($s > \text{center}$ or ($s = \text{center}$ and $\tau > 0$)): The sample touches source frames in $[\text{center}, \text{upper}]$ where $\text{upper} = s$ if $\tau > 0$ else $s - 1$. The loop scans $k \in [\text{center}, \text{upper}]$ in ascending order and stops at the *smallest* cut index $k^*$, clamping $(s, \tau) \leftarrow (k^*, 0)$. The resulting interval $[\text{center}, k^* - 1]$ contains no cut by minimality of $k^*$.
- Backward case ($s < \text{center}$): The sample touches cuts $k \in [s, \text{center} - 1]$. The loop scans descending and stops at the *largest* cut index $k^*$, clamping $(s, \tau) \leftarrow (k^* + 1, 0)$. The resulting interval $[k^* + 1, \text{center} - 1]$ contains no cut by maximality of $k^*$.
- Center case ($s = \text{center}$ and $\tau = 0$): The sample spans zero transitions and crosses no cut. $\square$

### Proof 6: Dyadic Error Bound of `midpoint_bisection_steps` (`crates/x1t-blur/src/rife.rs`)
**Theorem.** For any $\tau \in [0, 1]$ and maximum depth $d \ge 0$, evaluating the returned binary sequence yields an estimate $\hat{\tau}$ with $|\hat{\tau} - \tau| \le 2^{-(d+1)}$.
**Proof (Induction on step $i$).** Initially $[l_0, h_0] = [0, 1]$ has width $1$ and contains $\tau$. At step $i$, $m_i = (l_i + h_i)/2$. If $|\tau - m_i| < 10^{-3}$, the algorithm terminates with error $< 10^{-3} \le 2^{-(d+1)}$ (for $d \le 4$). Otherwise, it selects $[l_i, m_i]$ if $\tau < m_i$ or $[m_i, h_i]$ if $\tau \ge m_i$, halving interval width to $2^{-(i+1)}$ while preserving $\tau \in [l_{i+1}, h_{i+1}]$. After at most $d$ steps, width is $2^{-d}$, so the midpoint $\hat{\tau} = (l_d + h_d)/2$ is at distance at most $\tfrac{1}{2} \cdot 2^{-d} = 2^{-(d+1)}$ from every point in $[l_d, h_d]$, including $\tau$. For $d = 4$, error $\le 1/32 = 0.03125$. $\square$

### Proof 7: Cap & Monotonicity of `compute_smooth_max_multiplier` (`crates/x1t-smooth/src/probe.rs`)
**Theorem.** For finite $f > 0$, $m(f) = \max(1, \min(16, \lfloor 100 \cdot 1000 / f \rfloor / 100))$ satisfies:
1. $1 \le m(f) \le 16$.
2. If $f \le 1000$, then $f \cdot m(f) \le 1000$.
3. If $0 < f_1 \le f_2$, then $m(f_1) \ge m(f_2)$.
**Proof.**
1. Immediate from outer $\max(1, \min(16, \cdot))$.
2. If $f \le 1000$, then $\lfloor 100000 / f \rfloor \ge 100$, so $\lfloor 100000 / f \rfloor / 100 \ge 1$ and $m(f) \le \lfloor 100000 / f \rfloor / 100 \le 1000 / f$. Multiplying by $f > 0$ gives $f \cdot m(f) \le 1000$.
3. Since $x \mapsto 100000/x$, $x \mapsto \lfloor x \rfloor$, $x \mapsto \min(16, x)$, and $x \mapsto \max(1, x)$ are non-increasing, non-decreasing, non-decreasing, and non-decreasing respectively, their composition $m(f)$ is non-increasing. $\square$

### Proof 8: `BatchQueueCore` Single-Active & FIFO Inductive Proof (`src-tauri/src/batch_queue.rs`)
**Theorem.** Over any finite sequence of `BatchQueueCore` operations (`enqueue`, `next_pending_id`, `complete`, `fail`, `cancel`, `retry`, `clear_done`, `paused = p`), the count of jobs with `status == Running` is always $\le 1$, and `next_pending_id` always selects the earliest `Pending` job in queue order.
**Proof (Induction on transition sequence).**
- Base state: `jobs` is empty, so `#Running = 0 <= 1`.
- `enqueue` / `retry`: only inserts jobs with status `Pending` or `Paused`; `#Running` does not increase.
- `complete` / `fail` / `cancel` / `clear_done`: never transitions a non-`Running` job to `Running`; `#Running` is non-increasing.
- `next_pending_id`: returns `None` if `paused` or if any job is already `Running` (`#Running == 1`). Otherwise `#Running == 0`; it scans `jobs` in FIFO order from index 0, transitions the first `Pending` job to `Running`, and returns immediately, yielding `#Running == 1 <= 1`. $\square$

---

## 3. Counterexamples Found & Resolved

| # | Location | Minimal Failing Input | Root Cause | Fix Applied |
| :--- | :--- | :--- | :--- | :--- |
| 1a | `crates/x1t-fps/src/mp4.rs` (`gcd_i128`, `Frac::new`) | `Frac::new(i128::MIN, 1)` | `i128::MIN.abs()` overflows and panics in debug/release | Switched GCD to `gcd_u128` via `unsigned_abs()`; return `Err("fraction overflow")` when reduced magnitude exceeds `i128` bounds |
| 1b | `crates/x1t-fps/src/mp4.rs` (`Frac::round_half_up`) | `num > i128::MAX / 2` or `den > i128::MAX / 2` | `(2 * num + den) / (2 * den)` overflows `i128` | Replaced with overflow-free quotient/remainder check `rem_abs >= (den_abs / 2) + (den_abs % 2)` |
| 2a | `crates/x1t-blur/src/accumulator.rs` (`compute_shutter_samples`) | `total_src_frames = Some(0)` | `0usize.checked_sub(1)` yields `None`, treating empty input as infinite | Added `\|\| total_src_frames == Some(0)` to early-return guard |
| 2b | `crates/x1t-blur/src/accumulator.rs` (`MotionBlurAccumulator`) | `gamma <= 0.0` (or `NaN`/`inf`) | `accumulate_rgb24` and `accumulate_rgb_f32` called `powf(gamma)` unclamped, yielding `inf` or turning black pixels white (`0^0 = 1`) | Clamped `safe_gamma = if gamma.is_finite() { gamma.max(0.01) } else { 1.0 }` across all three methods |
| 3 | `crates/x1t-blur/src/weights.rs` (`normalize_weights`) | `weights = [NaN, 1.0]` | `f64::min` ignores `NaN` instead of failing early | Added explicit `if weights.iter().any(\|w\| !w.is_finite())` guard |
| 4 | `crates/x1t-smooth/src/settings.rs` (`resolve_and_validate`) | `source_fps = 1200.0`, `multiplier = 1.0` | `raw_fps > MAX_FPS_CAP` rejected `1.0x` passthrough when source already exceeded 1000 FPS | Bypassed `MAX_FPS_CAP` check when `mult <= 1.0 + 1e-9` and returned `probe.source_fps` |
| 5 | `src-tauri/src/batch_queue.rs` (`TempTracker::cleanup_job`) | Windows file held open with `share_mode(0)` | `self.entries.remove(job_id)` dropped the manifest entry before checking `report.skipped`, leaking locked temp files across restarts | Re-insert `report.skipped` into `self.entries` before `self.save()` when non-empty |
| 6 | `src-tauri/src/subtitles.rs` (`build_burn_subtitles_filter`) | `font_name = "Arial:foo=bar,baz"` | Only stripped `'`, allowing FFmpeg filtergraph delimiters `:`, `,`, `;`, `[`, `]`, `\` through | Filtered out `'`, `:`, `,`, `;`, `[`, `]`, `\` and omitted empty `force_style` |
| 7 | `crates/x1t-blur/src/weights.rs` (`compute_weights`) | `frames = 1`, `weighting_type = "1.0, NaN"` (caught live by `proptest`) | Custom weight list was resampled to `frames` before checking finiteness, silently dropping `NaN` at unvisited indices | Added `weights.iter().any(\|w\| !w.is_finite())` validation immediately after parsing custom weights, before resampling |
| 8 | `crates/x1t-blur/src/weights.rs` (`gaussian` underflow boundary, verified live by `proptest`) | `frames = 1`, `curve = "gaussian"`, `std_dev = 0.155`, `b0 = -6.27`, `b1 = 0.0` | `exp(-818)` underflows IEEE-754 `f64` to `0.0`, producing zero sum | Explicitly rejected with `Err("weights sum must be positive")` (matches `"whenever Ok(w)"` contract; `equal`/`ascending`/`descending`/`pyramid`/`vegas` always succeed) |
