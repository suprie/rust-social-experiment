# Rust Social feed design resources

## Knowledge

- [Feed implementation](src/store.rs) defines timeline selection, delivery writes, follow backfill, and the author lock. Start with `posts` and `change_follow`.
- [Delivery schema](benchmark/feed.sql) defines the delivery key, recipient indexes, and post deletion cascade.
- [Feed conformance checks](benchmark/conformance.py) exercise backfill, unfollow, and concurrent publish and graph changes.
- [Benchmark Feed Fan Out on Write](https://chatgpt.com/space/page_bab48997104c8191bf33ad6ec8d6fd92) specifies why both modes preserve current-follow visibility.
- [PostgreSQL advisory locks](https://www.postgresql.org/docs/18/explicit-locking.html#ADVISORY-LOCKS) explains the transaction-scoped lock the write mode uses to order changes for one author.
- [PostgreSQL Repeatable Read](https://www.postgresql.org/docs/18/transaction-iso.html#XACT-REPEATABLE-READ) explains the stable snapshot used when one timeline response needs several queries.
