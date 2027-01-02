# Chapter 25 — `v0.2.0` Foundation: `livora-ipc` Protocol & Headless `livora-engine` Daemon

## Summary

Begins Livora `v0.2.0`'s split-brain micro-service architecture while keeping the native Rust `eframe`/`wgpu` desktop studio (Option A) unchanged and risk-free until media worker handoff lands.

## Changes

- **`livora-pc/crates/livora-ipc`**
  - Zero-extra-dependency length-prefixed JSON protocol (`4-byte BE` length capped at `1 MiB`).
  - Constant-time session token comparison (`constant_time_eq`).
  - Versioned commands (`Auth`, `Ping`, `GetState`, `GetHealth`, `ListScenes`, `SwitchScene`, `StartStream`, `StopStream`, `StartRecord`, `StopRecord`, `SaveReplay`, `SetMute`, `SetGain`, `GetLogs`, `Shutdown`) and real `EngineHealthSnapshot` fields matching `PcStreamStats` (`fps`, `capture_fps`, `speed_x`, `quantizer`, `dup_frames`, `dropped_frames`, `total_size_mb`, `audio_dropped_chunks`, `audio_queue_len`, `process_ram_mb`, `cpu_percent`).
  - Unit tests verifying framing roundtrips, oversized header rejection, and constant-time comparison.
- **`livora-pc/apps/livora-engine`**
  - Headless daemon binary with zero GUI dependencies, defaulting to loopback `127.0.0.1:19874`.
  - Requires session token auth (`LIVORA_ENGINE_TOKEN` or persisted `%APPDATA%\Livora\engine.token`) for all commands except `Ping`.
  - Wired to real `StudioConfig::load()`, `PcStreamEngine`, `sample_system_metrics()`, and redacted `recent_logs()`.
  - Unit test proving unauthorized rejection, constant-time auth, clamped gain updates, real health snapshots, and clean shutdown.
- **Workspace**
  - Registered `crates/livora-ipc` and `apps/livora-engine` in `livora-pc/Cargo.toml` so CI automatically compiles and tests both.
