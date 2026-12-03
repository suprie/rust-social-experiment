\if :write_feed
EXPLAIN (ANALYZE, BUFFERS, SETTINGS)
SELECT post_id, created_at FROM feed_deliveries WHERE recipient_id = :viewer
ORDER BY created_at DESC, post_id DESC LIMIT 21;
\else
EXPLAIN (ANALYZE, BUFFERS, SETTINGS)
SELECT posts.* FROM posts
WHERE posts.author_id IN (
    SELECT id FROM users WHERE id = :viewer
    UNION ALL
    SELECT followee_id FROM follows WHERE follower_id = :viewer
)
ORDER BY posts.created_at DESC, posts.id DESC LIMIT 21;
\endif

EXPLAIN (ANALYZE, BUFFERS, SETTINGS)
SELECT follower_id AS peer_id, created_at FROM follows WHERE followee_id = 1
ORDER BY created_at DESC, follower_id DESC LIMIT 21;

EXPLAIN (ANALYZE, BUFFERS, SETTINGS)
SELECT post_id, count(*) AS total FROM likes WHERE post_id IN (1, 2, 3)
GROUP BY post_id;
