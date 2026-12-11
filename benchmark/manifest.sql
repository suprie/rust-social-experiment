WITH
follower_counts AS (
    SELECT u.id, count(f.follower_id) AS n FROM users u LEFT JOIN follows f ON f.followee_id = u.id GROUP BY u.id
),
following_counts AS (
    SELECT u.id, count(f.followee_id) AS n FROM users u LEFT JOIN follows f ON f.follower_id = u.id GROUP BY u.id
),
metrics AS (
    SELECT 'followers' AS metric, n FROM follower_counts
    UNION ALL SELECT 'following', n FROM following_counts
    UNION ALL SELECT 'likes', count(l.user_id) FROM posts p LEFT JOIN likes l ON l.post_id = p.id GROUP BY p.id
    UNION ALL SELECT 'comments', count(c.id) FROM posts p LEFT JOIN comments c ON c.post_id = p.id GROUP BY p.id
),
distributions AS (
    SELECT metric, jsonb_build_object(
        'min', min(n), 'max', max(n), 'mean', round(avg(n), 2),
        'p50_p95_p99', percentile_disc(ARRAY[0.5, 0.95, 0.99]) WITHIN GROUP (ORDER BY n)
    ) AS stats FROM metrics GROUP BY metric
)
SELECT jsonb_build_object(
    'seed', :seed, 'postgres', current_setting('server_version'),
    'users', :users, 'posts_per_user', :posts_per_user, 'comments_stride', :comments_hot,
    'argon2_parameters', (SELECT split_part(password_hash, '$', 4) FROM users WHERE id = 1),
    'row_counts', jsonb_build_object(
        'users', (SELECT count(*) FROM users), 'posts', (SELECT count(*) FROM posts),
        'follows', (SELECT count(*) FROM follows), 'likes', (SELECT count(*) FROM likes),
        'comments', (SELECT count(*) FROM comments)
    ),
    'high_author', jsonb_build_object('id', '1', 'followers', (SELECT n FROM follower_counts WHERE id = 1)),
    'low_author', (SELECT jsonb_build_object('id', id::text, 'followers', n)
        FROM follower_counts WHERE id > 1 AND n > 0 ORDER BY n, id LIMIT 1),
    'distributions', (SELECT jsonb_object_agg(metric, stats) FROM distributions)
) || CASE WHEN :'fixture_size' = 'comparison' THEN jsonb_build_object(
    -- Reference deletes the celebrity's post, then one post from each of 1,000 hot authors.
    -- Cover those same 1,000 slots with four distinct posts per hot author.
    -- Leave each author's first post (ordinary mixed traffic) and last post (cursors) alone.
    'delete_post_ids', ARRAY[:posts_per_user - 1] || ARRAY(
        SELECT (author - 1) * :posts_per_user + :posts_per_user - 1 - pass
        FROM generate_series(0, 3) AS pass
        CROSS JOIN generate_series(2, :hot_users + 1) AS author
        ORDER BY pass, author
    )
) ELSE '{}'::jsonb END;
