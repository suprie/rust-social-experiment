BEGIN;

INSERT INTO users (id, username, password_hash, display_name, bio, created_at)
SELECT id, 'user_' || id, :'fixture_hash', 'Fixture user ' || id, 'Benchmark fixture',
       TIMESTAMPTZ '2025-01-01 00:00:00+00'
FROM generate_series(1, :users) id;

INSERT INTO posts (id, author_id, body, created_at)
SELECT id, (id - 1) / :posts_per_user + 1, 'Fixture post ' || id,
    TIMESTAMPTZ '2025-06-01 00:00:00+00'
        + ((id / 2 + :seed::bigint * 7) % (:users * :posts_per_user)) * interval '1 microsecond'
FROM generate_series(1, :users * :posts_per_user) id;

INSERT INTO follows (follower_id, followee_id, created_at)
SELECT id, 1, TIMESTAMPTZ '2025-03-01 00:00:00.123456+00'
FROM generate_series(2, :celebrity_followers + 1) id;

WITH pools AS (
    SELECT id, start_id, pool_size, slots,
           (id >= start_id AND id < start_id + pool_size)::integer AS exclude_self
    FROM generate_series(1, :users) id
    CROSS JOIN LATERAL (VALUES
        (2, :hot_users, :regular_degree / 5),
        (2 + :hot_users, :users - :hot_users - 1,
            :regular_degree - :regular_degree / 5 + (id <= :extra_edges)::integer)
    ) AS pool(start_id, pool_size, slots)
), slots AS (
    SELECT *, (id::bigint * 104729 + :seed::bigint * 23 + slot) % (pool_size - exclude_self) AS position
    FROM pools CROSS JOIN LATERAL generate_series(0, slots - 1) slot
)
INSERT INTO follows (follower_id, followee_id, created_at)
SELECT id, start_id + position + (exclude_self = 1 AND start_id + position >= id)::integer,
       TIMESTAMPTZ '2025-03-02 00:00:00+00' + position / 2 * interval '1 microsecond'
FROM slots;

INSERT INTO likes (post_id, user_id)
SELECT p.id, (p.id * 104729 + :seed::bigint * 17 + slot) % :users + 1
FROM posts p
CROSS JOIN LATERAL generate_series(
    1, CASE WHEN p.id % 10 = 0 THEN :likes_hot ELSE :likes_ordinary END
) slot;

INSERT INTO comments (id, post_id, author_id, body, created_at)
SELECT (p.id - 1) * :comments_hot + slot, p.id,
    CASE WHEN slot = 1 THEN p.author_id ELSE (p.id * 104729 + :seed::bigint * 19 + slot) % :users + 1 END,
    'Fixture comment ' || slot,
    p.created_at + (slot / 2 + 10) * interval '1 microsecond'
FROM posts p
CROSS JOIN LATERAL generate_series(
    1, CASE WHEN p.id % 10 = 0 THEN :comments_hot ELSE :comments_ordinary END
) slot;

SELECT setval(pg_get_serial_sequence('users', 'id'), (SELECT max(id) FROM users));
SELECT setval(pg_get_serial_sequence('posts', 'id'), (SELECT max(id) FROM posts));
SELECT setval(pg_get_serial_sequence('comments', 'id'), (SELECT max(id) FROM comments));
COMMIT;
ANALYZE;
