BEGIN;
CREATE TABLE feed_deliveries (
    recipient_id bigint NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    post_id bigint NOT NULL REFERENCES posts (id) ON DELETE CASCADE,
    author_id bigint NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at timestamptz(6) NOT NULL,
    PRIMARY KEY (recipient_id, post_id)
);
CREATE INDEX feed_deliveries_timeline_idx
    ON feed_deliveries (recipient_id, created_at DESC, post_id DESC);
CREATE INDEX feed_deliveries_recipient_author_idx ON feed_deliveries (recipient_id, author_id);
CREATE INDEX feed_deliveries_post_idx ON feed_deliveries (post_id);
CREATE INDEX feed_deliveries_author_idx ON feed_deliveries (author_id);
COMMIT;
