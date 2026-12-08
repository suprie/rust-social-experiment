-- The delivery primary key and the follows primary key make each set unique.
-- Self-follows are forbidden, so author deliveries and follower deliveries are disjoint.
-- Equal cardinality plus membership of every actual row proves equality.
WITH posts_per_author AS (
    SELECT author_id, count(*) AS posts
    FROM posts
    GROUP BY author_id
)
SELECT
    (SELECT count(*) FROM feed_deliveries) = (
        COALESCE((SELECT sum(posts) FROM posts_per_author), 0) +
        COALESCE((
            SELECT sum(p.posts)
            FROM follows f JOIN posts_per_author p ON p.author_id = f.followee_id
        ), 0)
    )
    AND NOT EXISTS (
        SELECT FROM feed_deliveries d
        LEFT JOIN posts p ON p.id = d.post_id
        LEFT JOIN follows f ON f.follower_id = d.recipient_id AND f.followee_id = d.author_id
        WHERE d.author_id IS DISTINCT FROM p.author_id
            OR d.created_at IS DISTINCT FROM p.created_at
            OR (d.recipient_id <> d.author_id AND f.follower_id IS NULL)
    );
