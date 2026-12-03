BEGIN;
-- Run while the application is stopped so the rebuild observes the restored fixture.
LOCK TABLE posts, follows, feed_deliveries IN SHARE ROW EXCLUSIVE MODE;
TRUNCATE feed_deliveries;
INSERT INTO feed_deliveries (recipient_id, post_id, author_id, created_at)
SELECT author_id, id, author_id, created_at FROM posts
UNION ALL
SELECT f.follower_id, p.id, p.author_id, p.created_at
FROM follows f JOIN posts p ON p.author_id = f.followee_id;
COMMIT;
ANALYZE feed_deliveries;
