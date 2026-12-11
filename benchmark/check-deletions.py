#!/usr/bin/env python3
"""Verify the mixed workload's reserved delete targets on the restored fixture."""

import json
from collections import Counter
import os
from pathlib import Path
import subprocess
import sys

manifest = json.loads((Path(os.environ["FIXTURE_DIR"]) / "manifest.json").read_text())
users = manifest["users"]
posts = manifest["posts_per_user"]
stride = manifest["comments_stride"]
# k6 can start an iteration at the window boundary. Include that block.
last_owner = int(os.environ["RATE"]) * int(os.environ["MEASURE_SECONDS"]) // 100 + 1
if not (1 <= last_owner <= users and posts >= 3 and stride >= 1):
    sys.exit("Use a larger fixture or a shorter mixed measurement window.")

reserved = manifest.get("delete_post_ids", [])[:last_owner]
if any(type(post_id) is not int or not 1 < post_id <= users * posts for post_id in reserved):
    sys.exit("Reserved post IDs must refer to fixture posts.")
post_ids = [*reserved, *(owner * posts - 1 for owner in range(len(reserved) + 1, last_owner + 1))]
if len(set(post_ids)) != last_owner:
    sys.exit("Reserved post IDs must be distinct.")
post_array = ",".join(map(str, reserved))

statement = f"""
BEGIN READ ONLY;
WITH targets AS (
    SELECT owner, (owner - 1) * {posts} + 1 AS first_post,
           COALESCE(reserved.post_id, owner * {posts} - 1) AS post_id
    FROM generate_series(1, {last_owner}) AS owners(owner)
    LEFT JOIN unnest(ARRAY[{post_array}]::bigint[]) WITH ORDINALITY AS reserved(post_id, slot)
        ON reserved.slot = owner
)
SELECT targets.post_id, p.author_id, (
    SELECT count(*) FROM follows f WHERE f.followee_id = p.author_id
)
FROM targets
JOIN posts p ON p.id = targets.post_id AND p.author_id = (targets.post_id - 1) / {posts} + 1
JOIN posts parent ON parent.id = first_post AND parent.author_id = owner
JOIN comments c ON c.id = (first_post - 1) * {stride} + 1
    AND c.author_id = owner AND c.post_id = first_post
WHERE (targets.post_id - 1) % {posts} BETWEEN 1 AND {posts} - 2
ORDER BY owner;
ROLLBACK;
"""
result = subprocess.check_output(
    ["psql", "-XqAt", "--dbname", os.environ["DATABASE_URL"], "-v", "ON_ERROR_STOP=1", "-c", statement],
    text=True,
)
targets = [tuple(map(int, line.split("|"))) for line in result.splitlines()]
if len(targets) != last_owner:
    sys.exit(f"Delete preflight verified {len(targets)} of {last_owner} target pairs. Check the fixture.")
planned = targets[:last_owner - 1]  # The final block is reserved for a possible boundary iteration.
evidence = {
    "posts": len(planned),
    "distinct_authors": len({author for _, author, _ in planned}),
    "followers": dict(sorted(Counter(followers for _, _, followers in planned).items())),
}
(Path(os.environ["RUN_DIR"]) / "delete-fanout.json").write_text(json.dumps(evidence, indent=2) + "\n")
print(f"Delete preflight verified {last_owner} reserved post and comment pairs.")
