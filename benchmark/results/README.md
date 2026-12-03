# Local verification

Run on 3 December 2026 with Rust 1.99.0, Laravel Rust 0.1.5, PostgreSQL 18.6, and k6 1.8.3. The API used a native optimized build and PostgreSQL ran in a local Docker VM.

- [Reference fixture manifest](reference-fixture.json) records 100,000 users, 1 million posts, 5 million follows, 10 million likes, and 2 million comments. The 10,000-follower author is user 1. The low-follower author is user 1827 with 39 followers.
- The same HTTP and PostgreSQL conformance suite passed for read and write feeds on restored 200-account fixtures, including overlapping publish and follow changes. The read feed also passed the suite on the full 100,000-account fixture. The final write-feed table matched the source graph on the small fixture.
- [High-fan-out check](high-fanout-check.json) used the reference author's 10,000 follower edges in a disposable database. A publish committed 10,001 deliveries. Unfollow removed the target delivery, refollow restored it, and post deletion removed all 10,001.
- [k6 smoke summaries](local-smoke.json) cover all five workloads in both modes. Runs lasted five seconds at 20 offered RPS for protected traffic and 2 RPS for login. All ten runs had zero unexpected HTTP failures and zero dropped iterations. Each run used the 200-account fixture with diagnostics enabled. The high-follower author in that fixture has 40 followers.

The Docker image built from the pinned Rust toolchain and passed conformance plus a short contention test with app resource limits applied.

The local VM has 2 GiB total memory. The reference resource-capped run matrix requires a larger host and separate load generation. The smoke window and sample sizes leave sustainable RPS, P99 target compliance, and the first bottleneck unmeasured.
