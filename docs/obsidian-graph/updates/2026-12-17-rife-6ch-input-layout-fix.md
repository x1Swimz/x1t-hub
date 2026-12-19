---
tags: [type/update, status/done]
date: 2026-12-17
scope: rife-input-layout-fix
---

# RIFE 6-Channel & Timestep Input Layout Fix

Back to [[update]]

## Root Cause

- Inspected installed ONNX models under `~/.x1t-hub/runtime/blur/models`:
  - `rife_v4.26_heavy_scale10.onnx`: 2 inputs — `input: float32 [batch_size, 6, height, width]`, `timestep: float32 [batch_size, 1, 1, 1]`.
  - `rife_v4.25_lite_scale10.onnx`: 3 inputs — `img0: float32 [1, 3, h, w]`, `img1: float32 [1, 3, h, w]`, `timestep: float32 [1, 1, 1, 1]`.
- `OrtRifeInterpolator` previously assumed `< 3` inputs always meant a single concatenated tensor with `ch.max(7)` channels and ignored `inputs[1]`, causing `Got: 7 Expected: 6` on `RIFE v4.26 Heavy`, and treated 3-input `[1, 1, 1, 1]` timestep tensors as spatial `[1, 1, ph, pw]`.

## Changes

- Added `TimestepShape`, `InputLayout`, `detect_timestep_shape`, `detect_input_layout`, `fill_midpoint_bisection_steps`, and `midpoint_bisection_steps` in `crates/x1t-blur/src/rife.rs`:
  - **Layout A (`ConcatChannels(ch)`):** 1 input `[1, C, H, W]` (`C >= 7`, timestep in channel 6 + optional grid).
  - **Layout B (`TwoInputsConcat6` / `ThreeInputs`):** 6-channel `[1, 6, H, W]` (or dual `[1, 3, H, W]`) + separate `timestep` tensor honoring exact shape (`[1]`, `[1, 1]`, `[1, 1, 1, 1]`, `[1, 1, ph, pw]`) and dtype (`f16`/`f32`).
  - **Layout C (`Concat6FixedMidpoint`):** 1 input `[1, 6, H, W]` fixed `t = 0.5` with iterative midpoint bisection up to depth `MAX_MIDPOINT_BISECTION_DEPTH = 4` using reusable `bisect_lo`, `bisect_hi`, and `bisect_steps` buffers (zero per-frame heap allocations).
- Added unit tests `detect_input_layout_handles_all_rife_signatures` and `midpoint_bisection_steps_converges_for_standard_and_arbitrary_tau`.

## Verification

- `.\scripts\qc.ps1` exited `0` (all 8 gates passed: `cargo fmt --check` workspace & `src-tauri`, `tsc --noEmit`, `next build`, `cargo clippy` workspace & `src-tauri`, `cargo test` workspace including `19` `x1t-blur` tests, and `cargo test` `src-tauri` `63` tests).

## Files Modified

- `crates/x1t-blur/src/rife.rs`

## Connected Modules

- [[x1t-blur]]
- [[x1t-smooth]]
