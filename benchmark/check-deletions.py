#!/usr/bin/env python3
"""Verify the mixed workload's reserved delete targets on the restored fixture."""

import json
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

statement = f"""
BEGIN READ ONLY;
WITH targets AS (
    SELECT owner, (owner - 1) * {posts} + 1 AS first_post
    FROM generate_series(1, {last_owner}) AS owners(owner)
)
SELECT count(*) FROM targets
JOIN posts p ON p.id = first_post + {posts} - 2 AND p.author_id = owner
JOIN posts parent ON parent.id = first_post AND parent.author_id = owner
JOIN comments c ON c.id = (first_post - 1) * {stride} + 1
    AND c.author_id = owner AND c.post_id = first_post;
ROLLBACK;
"""
result = subprocess.check_output(
    ["psql", "-XqAt", "--dbname", os.environ["DATABASE_URL"], "-v", "ON_ERROR_STOP=1", "-c", statement],
    text=True,
)
if int(result.strip()) != last_owner:
    sys.exit(f"Delete preflight verified {result.strip()} of {last_owner} target pairs. Check the fixture.")
print(f"Delete preflight verified {last_owner} reserved post and comment pairs.")
