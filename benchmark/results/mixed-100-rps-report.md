# rust-social mixed-workload benchmark at 100 RPS

The Laravel ORM and direct SQLx runs each completed about 100 requests per second, including failures. Both returned HTTP 404 for all 1,200 scheduled deletes, resulting in a 2.00% unexpected failure rate against the benchmark limit of less than 0.1%. SQLx had a lower median latency on all 13 operations with successful samples in both runs. ORM had a lower P99 on 9 of those 13 operations. The supplied runs establish neither a passing benchmark result at 100 RPS nor a sustainable throughput limit.

## Run results

The k6 traffic captures are dated 4 December 2026. Each measurement summary specifies a 600-second window, 100 offered RPS, seed `20261202`, and diagnostics disabled. The directory names indicate read-feed mode. The mixed workload schedules 79% reads and 21% writes, including 1% post deletes and 1% comment deletes. [Benchmark scenario](../scenarios.js)

| Run directory | Completed | Successful | Completed RPS | Successful RPS | Unexpected failures | Dropped iterations |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `read-laravel-orm.json` | 60,001 | 58,801 | 100.00 | 98.00 | 1,200 (2.00%) | 0 |
| `read-laravel-sqlx-2` | 60,000 | 58,800 | 100.00 | 98.00 | 1,200 (2.00%) | 0 |

Rates divide request counts by the configured measurement window. Completed requests include failed responses and exclude setup traffic. Raw points confirm 600 `deletePost` and 600 `deleteComment` responses with HTTP 404 in each named implementation run. Every other measured request returned its expected status. The artifacts do not establish why the targeted records returned 404.

Neither measurement directory contains a warm-up summary.

## Successful-request latency

Each cell shows P50 / P95 / P99 in milliseconds. The target applies to P99. A dash means the operation had zero successful samples.

| Operation | P99 target (ms) | Laravel ORM | Laravel SQLx |
| --- | ---: | ---: | ---: |
| `getTimeline` | 300 | 3.28 / 12.44 / 24.23 | 3.00 / 11.32 / 33.25 |
| `getPost` | 100 | 2.58 / 10.23 / 21.20 | 2.33 / 10.50 / 28.38 |
| `getUser` | 100 | 1.99 / 7.76 / 17.21 | 1.89 / 10.96 / 42.14 |
| `listUserPosts` | 200 | 2.84 / 10.70 / 20.75 | 2.55 / 10.03 / 20.04 |
| `listFollowers` | 200 | 2.81 / 10.53 / 18.93 | 2.57 / 10.81 / 21.39 |
| `listFollowing` | 200 | 2.63 / 9.97 / 18.78 | 2.43 / 11.16 / 44.16 |
| `listComments` | 200 | 2.52 / 10.79 / 26.58 | 2.32 / 10.35 / 22.15 |
| `followUser` | 200 | 3.24 / 13.16 / 33.42 | 3.08 / 11.14 / 34.04 |
| `unfollowUser` | 200 | 3.34 / 11.86 / 32.13 | 3.16 / 11.71 / 29.95 |
| `likePost` | 150 | 3.25 / 12.91 / 34.42 | 3.03 / 13.33 / 48.39 |
| `unlikePost` | 150 | 3.30 / 13.87 / 34.81 | 3.04 / 11.46 / 39.42 |
| `createPost` | 200 | 3.23 / 12.36 / 34.81 | 3.11 / 10.98 / 25.05 |
| `createComment` | 200 | 3.58 / 14.11 / 39.77 | 3.42 / 12.74 / 52.66 |
| `deletePost` | 200 | — | — |
| `deleteComment` | 200 | — | — |

In both runs, each of the 13 non-delete operations exceeded 1,000 successful samples and recorded a P99 below its target. At 100 RPS and a 1% share per delete operation, the schedule needs at least 1,000 seconds to generate 1,000 attempts per operation, assuming zero dropped iterations. The benchmark requires at least 1,000 successful samples per operation for P99 assessment. [Benchmark criteria](../../laravel-orm/README.md#reproduce-the-benchmark)

## Comparison limits

Each named implementation has one measurement with traffic at one load level. The exports lack fixture checksums, run metadata, passing correctness evidence, and database and resource captures. Common fixture state and resource limits therefore remain unverified, and the observed latency differences cannot be attributed to the database access layer alone.

Source artifacts are under `~/Workspaces/benchmark-result`. Request counts and latencies come from `k6.json`. Response statuses and drops were checked against `k6-points.json.gz`.

## Later local evidence

The December 6 shared-component conformance logs record four passing checks for each of the three variants in both feed modes on the smoke fixture. They verify the API and feed invariants at that scale.

A later local 1,000 RPS mixed capture in `benchmark/output/k6-measure.jBDMd8fu` recorded 598,387 completed requests, no unexpected failures and 1,614 dropped iterations. Its artifacts omit the implementation and host metadata needed to attribute the result. A separate local 100 RPS capture in `benchmark/output/matrix/read-coba.json` recorded 59,988 completed requests, no unexpected failures and 13 dropped iterations. Neither passes the zero-drop rule or provides a matched comparison. The historical delete failures remain unexplained by those artifacts.
