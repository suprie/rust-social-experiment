#!/usr/bin/env python3
"""Record the image content and runtime config across isolated Compose projects."""

import json
import sys

image, = json.load(sys.stdin)
config = image["Config"]
labels = config.get("Labels") or {}
# Compose tags the same build with each matrix's project name.
config["Labels"] = {key: value for key, value in labels.items() if key != "com.docker.compose.project"}
print(json.dumps({
    "id": image["Id"],
    "content": {
        "architecture": image["Architecture"],
        "os": image["Os"],
        "layers": image["RootFS"]["Layers"],
        "config": config,
    },
}, sort_keys=True))
