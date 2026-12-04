# SQLx database layer

The API uses direct SQLx queries for authentication, profiles, following, posts, likes, comments, and both timeline modes. Each database-backed request uses one transaction. Reads use a read-only repeatable-read snapshot. Fan-out writes use the per-author advisory lock and commit with the source changes.
