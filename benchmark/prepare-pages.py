#!/usr/bin/env python3
"""Capture fixed, viewer-scoped cursor samples before a measured run."""

import json
import os
from pathlib import Path
import sys
from urllib.parse import urlencode
from urllib.request import Request, urlopen

fixture = Path(os.environ.get("FIXTURE_DIR", "benchmark/output/fixture"))
base = os.environ.get("BASE_URL", "http://127.0.0.1:8000").rstrip("/") + "/v1"
tokens = (fixture / "tokens.txt").read_text().splitlines()
per_user = json.loads((fixture / "manifest.json").read_text())["posts_per_user"]
pages = {}

for viewer in range(2, 18):
    for operation, path in {
        "getTimeline": "/timeline",
        "listUserPosts": f"/users/{viewer}/posts",
        "listFollowers": "/users/1/followers",
        "listFollowing": f"/users/{viewer}/following",
        "listComments": f"/posts/{viewer * per_user}/comments",
    }.items():
        depths = pages.setdefault(operation, [[], []])
        query = {"limit": 4}
        for group in depths:
            request = Request(f"{base}{path}?{urlencode(query)}",
                              headers={"Authorization": f"Bearer {tokens[viewer - 1]}"})
            with urlopen(request, timeout=30) as response:
                cursor = json.load(response)["next_cursor"]
            if not cursor:
                break
            query["cursor"] = cursor
            group.append({"url": f"{path}?{urlencode(query)}", "actor": viewer})

json.dump(pages, sys.stdout, indent=2)
print()
