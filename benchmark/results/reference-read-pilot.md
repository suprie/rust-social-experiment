# Laravel ORM reference pilot on 7 December 2026

The 20-minute run at 100 offered RPS completed 119,987 requests with zero unexpected responses. k6 dropped 14 iterations in a four-second burst about 96 seconds into measurement, so this run failed the zero-drop criterion. All 15 operations reached the 1,000-successful-sample minimum and their P99s were below their targets.

| Operation | Successful samples | P99 |
| --- | ---: | ---: |
| Timeline | 38,395 | 9.01 ms |
| Delete post | 1,200 | 8.53 ms |
| Delete comment | 1,200 | 6.31 ms |

Laravel ORM and PostgreSQL ran in Colima at 4 CPUs and 8 GiB configured. The app was capped at 1 CPU and 2 GiB, PostgreSQL at 2 CPUs and 4 GiB, and the app pool at 10 connections. k6 ran on the macOS host. Sampled peaks were 17.81% for app CPU, 31.67% for database CPU, and 14.1% for k6 process CPU as reported by macOS. Samples can miss brief spikes.

k6 started with 34 preallocated VUs and reached 39 allocated VUs. The raw points place all drops between 23:06:27 and 23:06:30 WIB. In that window, individual responses spent up to 443 ms waiting for the first response byte. Adjacent sampled seconds peaked at 22 ms before the burst and 9 ms after it. The cause of the stall is undetermined. Use identical explicit VU settings for the new comparison and keep the drop gate enabled.

The fixture has 100,000 accounts, 1 million posts, 5 million follows, 10 million likes, and 2 million comments. Its dump SHA-256 is `e94bfacb49d232e9998d9fded1c8ce0c2b4f912bef763b1f627f6ab2c806279a`. All four conformance checks passed on a separate restore. The measurement restored the same snapshot and verified 1,201 reserved post and comment pairs. Its read-only warm-up completed 12,008 requests with zero failures or drops, and the post-run state check passed.

The local evidence lives in `benchmark/output/rerun.FPcRlnjo`. The directory includes raw k6 points, resource samples, threshold results, fixture metadata, container limits, PostgreSQL captures, and hashes of the source files observed during the run. A matched implementation comparison still requires additional reference runs.

## Retry with explicit VU settings

The retry used the same fixture checksum, workload seed, container limits, pool cap, and 20-minute measurement. k6 used 80 preallocated VUs and a ceiling of 120. All 120,000 requests succeeded at 100 RPS with zero dropped iterations. Conformance and post-run checks passed, and all 15 operations met the sample and P99 thresholds.

| Operation | Successful samples | P99 |
| --- | ---: | ---: |
| Timeline | 38,400 | 7.80 ms |
| Delete post | 1,200 | 6.89 ms |
| Delete comment | 1,200 | 6.35 ms |

Every recorded delete returned HTTP 204. Sampled CPU peaks were 11.79% for the app, 20.25% for PostgreSQL, and 12.9% for k6 as reported by macOS. The local evidence is in `benchmark/output/rerun.2pfHgwaN`. This is one passing Laravel ORM read-feed observation at 100 RPS.

## Laravel SQLx storage interruption on 8 December 2026

The Laravel SQLx run used the same verified fixture, PostgreSQL image and settings, container limits, cursor inputs, and k6 warm-up settings as the passing ORM run. Conformance passed, and the read-only warm-up served 12,000 requests with zero failures or drops.

The host storage guard stopped the isolated benchmark services around 05:57:26 WIB when the Mac reported about 1.5 GiB free. The 20-minute measurement ended early and lacks the final database and resource checks. Raw points show 1,708 dropped iterations before the app exited. The first unexpected HTTP result coincides with the app exit. The preserved capture in `benchmark/output/rerun.t8Cobg0v` is ineligible for comparison. The approved, verified conformance restore was removed after its checks completed. The interrupted measurement database, summary, and raw capture were retained.

## First read-feed repeat across all three implementations

Each implementation passed a 20-minute mixed run at 100 offered RPS with the same fixture, workload settings, VU budgets, connection cap, resource limits, and PostgreSQL configuration. All 15 operations had at least 1,000 successful samples and met their P99 targets.

| Implementation | Successful requests | Unexpected responses | Dropped iterations |
| --- | ---: | ---: | ---: |
| Laravel ORM | 120,000 | 0 | 0 |
| Laravel SQLx | 120,001 | 0 | 0 |
| Axum SQLx | 120,001 | 0 | 0 |

The ORM evidence is in `benchmark/output/rerun.2pfHgwaN`. The SQLx evidence is in `benchmark/output/rerun.s8mmdxRp`. The matched comparison requires three repeats per implementation in each feed mode.

## Axum SQLx third read-feed attempt on 8 December 2026

The capture in `benchmark/output/rerun.5FzktsCY/read-axum-sqlx-3` recorded 117,805 successful requests and 2,196 dropped iterations. The drops clustered at the end of measurement, when k6 reached its 120-VU ceiling and some requests lasted more than 18 seconds. The host reported about 15.4 GiB of swap usage just after the run. The samples do not establish the cause of the stall. The run failed the zero-drop gate and its database and artifacts were retained. The retry uses the same 80 preallocated VUs, 120-VU ceiling, fixture, and offered rate as the eligible captures.

The retry in `benchmark/output/rerun.r5SH2xzr/read-axum-sqlx-3` was interrupted during warm-up after recording 313 dropped iterations and zero unexpected HTTP responses. Host swap-in and swap-out counters rose during warm-up. This attempt has no measurement and retains its scratch database. The runner now enforces the existing zero-drop and zero-unexpected-response warm-up checks before beginning measurement.

After host storage recovered, the retry in `benchmark/output/rerun.a8HASiUe/read-axum-sqlx-3` passed warm-up. Its measurement was interrupted after confirmed drops and preserved 39,554 successful requests and 744 dropped iterations. A restart of the idle Colima VM preserved its 4-CPU, 8-GiB profile and all saved databases. The next warm-up in `benchmark/output/rerun.50DVrbBY/read-axum-sqlx-3` dropped 1,623 iterations, and the warm-up gate stopped it before measurement. The host still reported approximately 16.5 GiB of swap in use after the last attempt. These captures remain outside the matched cohort.
