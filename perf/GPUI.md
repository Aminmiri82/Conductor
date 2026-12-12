# GPUI migration results

Measured on 12 December 2026 on an 8 GiB Apple M1 with macOS 27.2.1, AC power and Low Power Mode off. The baseline was the React/Tauri workspace at `e66106d`. The native workspace was `2d2a4d9`. Both source trees were clean. No production data or remote API endpoints were used.

## What changed

The app runs GPUI directly with the existing Rust request, repository and SQLite services. The editor uses [GPUI Component](https://github.com/longbridge/gpui-component/tree/b3273963e99fda5cc236553cfd8181814e7553d6) inputs. The response viewer indexes text on a worker and paints visible rows. Inactive tabs retain response metadata and editable drafts. The viewer can release a hidden document after 60 seconds and read it again when the window returns.

The [GPUI frame loop](https://github.com/zed-industries/zed/blob/1d217ee39d381ac101b7cf49d3d22451ac1093fe/crates/gpui/src/window.rs) can present a scene drawn before a display tick. Conductor uses this on macOS and caches unchanged panes. The first size-optimized implementation measured 24 ms p95 on the large body. Compiler optimization alone left most of the delay in place. Preparing the scene earlier brought it down to 16 ms. Release builds use full link-time optimization and preserve panic unwinding.

The project survey covered the [GPUI catalog](https://zed-industries.github.io/awesome-gpui/) and available project documentation. I examined selected implementation paths in [Zed](https://github.com/zed-industries/zed), [GetCat](https://github.com/finch-xu/GetCat), [Zest](https://github.com/dungmv/zest), [Request Eagle](https://github.com/gregor-tokarev/request-eagle) and [Project Phoenix](https://github.com/RoxasYTB/project-phoenix), an unofficial Discord client. The review focused on these implementation paths. I did not review every project’s full source.

## Measurements

Each cell is the median of five runs after a discarded warm-up. Memory is total physical footprint in MiB across the sampled processes, including WebKit helpers in the baseline. CPU is cumulative processor time over the stated interval. Lower is better for these rows.

| Workload | React/Tauri | GPUI |
| --- | ---: | ---: |
| Startup with empty database, typing scenario | 473 ms | 268 ms |
| Footprint after startup | 93.3 MiB | 46.9 MiB |
| URL keystroke p95 | 18 ms | 16 ms |
| Small body keystroke p95 | 18 ms | 16 ms |
| 1 MB body keystroke p95 | 22 ms | 16 ms |
| Footprint after editing 1 MB | 254.0 MiB | 99.9 MiB |
| Startup with 2,000 saved requests | 491 ms | 272 ms |
| Footprint after loading 2,000 requests | 113.8 MiB | 59.8 MiB |
| Import 2,000 requests | 91 ms | 80 ms |
| Open 20 tabs | 421 ms | 76 ms |
| Footprint with 10 MB response | 288.6 MiB | 111.7 MiB |
| Footprint 15 seconds after closing tabs | 278.6 MiB | 112.0 MiB |
| Open one linked request | 89 ms | 38 ms |
| Save one linked request | 56 ms | 35 ms |
| Ten tabs visible after edits and sends | 253.6 MiB | 89.5 MiB |
| Hidden for 10 minutes with large response | 148.3 MiB | 68.0 MiB |
| CPU over that hidden interval | 1,133 ms | 58 ms |
| Hidden for 10 minutes with body editor | 220.5 MiB | 70.0 MiB |
| CPU over that hidden interval | 984 ms | 387 ms |

The runs separated for each row under the [harness test](../scripts/perf/harness-results.ts) (two-sided p ≈ 0.008 per metric, without a multiple-comparison adjustment). The small-body median and linked repository rescan time were inconclusive.

The drivers changed with the UI. WebKit used paint callbacks. GPUI measures through frame submission, excluding display scanout. Scenario hashes differ. Treat elapsed times as directional. The two builds ran in separate batches. Some compilation and shorter benchmarks overlapped the React working-session run, particularly its long background periods. The corresponding GPUI working-session run ran on its own. These numbers characterize this machine and workload.

## Regressions and limits

- With the 2,000-request window visible and idle, CPU time over 15 seconds increased from 40 to 97 ms and wakeups increased from 8.6 to 62.2 per second. GPUI keeps a [macOS display link](https://github.com/zed-industries/zed/blob/1d217ee39d381ac101b7cf49d3d22451ac1093fe/crates/gpui_macos/src/display_link.rs) running while visible. The active ten-tab scenario and hidden intervals had fewer wakeups on GPUI.
- The scripted typing sequences took 3–4% longer end to end, including input pacing and driver overhead. Individual p95 samples improved. The GPUI process includes the UI, so its Rust heap and main-process CPU grew even where application-wide totals fell.
- Closing the large response released about 24 MiB of live Rust allocations. Physical footprint stayed near 112 MiB. An experimental allocator purge did not improve it and was removed.
- The macOS shipping executable measured 18,305,024 bytes against the 13,000,000-byte cap. The Cargo lockfile grew from 533 to 876 packages across platforms. The [size check](budgets.json) fails both limits. Neither limit was changed.
- Device-specific variable masks now live in SQLite. Browser-local mask preferences do not migrate. Reapply manual masks on the new client. Existing SQLite rows and repository data use the same storage and migration code.
- Automated UI verification and performance runs were on macOS. Production signing, live updates and Linux and Windows installation still need platform verification.

## Repeat the comparison

Use the [performance guide](../docs/01-architecture/01-performance.md). In each checkout run the corresponding command with a different output path. Omit `--skip-build` on the first invocation and after source changes.

```sh
pnpm perf:run --scenario typing --out /tmp/typing.json
pnpm perf:run --skip-build --scenario startup-large-collection --out /tmp/startup.json
pnpm perf:run --skip-build --scenario large-collection --out /tmp/large.json
pnpm perf:run --skip-build --scenario linked-repository --out /tmp/linked.json
pnpm perf:run --skip-build --scenario working-session --out /tmp/session.json
```

Run `pnpm perf:compare <before.json> <after.json>` in the GPUI checkout. Allow about two hours per build for the working-session scenario. For a quick functional check use `pnpm agent:smoke`.
