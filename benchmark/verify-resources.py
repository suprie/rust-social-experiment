#!/usr/bin/env python3
"""Check the host budget and record effective Docker limits and container state."""

import argparse
import json
from pathlib import Path
import sys

GIB = 1024**3
NANOCPU = 10**9
SERVICES = ("app", "db")


def profile(host, services):
    limits = {
        name: {
            "nanocpus": round(float(services[name].get("cpus", 0)) * NANOCPU),
            "memory": int(services[name].get("mem_limit", 0)),
        }
        for name in SERVICES
    }
    if any(any(item.values()) for item in limits.values()):
        cpu = sum(item["nanocpus"] for item in limits.values()) / NANOCPU
        memory = sum(item["memory"] for item in limits.values())
        if host["NCPU"] < cpu + 1 or host["MemTotal"] < memory + GIB:
            sys.exit(
                f"Docker reports {host['NCPU']} CPUs and {host['MemTotal'] / GIB:.2f} GiB. "
                f"The configured containers require {cpu + 1:g} CPUs and "
                f"{(memory + GIB) / GIB:.2f} GiB including host headroom. "
                "Increase Docker capacity or use the documented shared-host profile."
            )
    return {"host": host, "limits": limits}


def inspect(expected, containers):
    observed = {}
    for container in containers:
        name = container["Config"]["Labels"]["com.docker.compose.service"]
        config, state = container["HostConfig"], container["State"]
        limits = {"nanocpus": config["NanoCpus"], "memory": config["Memory"]}
        if limits != expected[name] or not state["Running"] or state["OOMKilled"]:
            sys.exit(f"{name} has different limits or is unhealthy. Limits = {limits}, status = {state['Status']}.")
        observed[name] = dict(
            limits, id=container["Id"], image=container["Image"],
            started_at=state["StartedAt"], restarts=container["RestartCount"],
        )
    if observed.keys() != expected.keys():
        sys.exit("Docker did not return both requested containers.")
    return observed


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("metadata", type=Path)
parser.add_argument("--inspect", action="store_true")
args = parser.parse_args()
metadata = json.loads(args.metadata.read_text())
config = json.load(sys.stdin)
print(json.dumps(inspect(metadata["limits"], config) if args.inspect else profile(metadata, config["services"])))
