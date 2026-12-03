#!/usr/bin/env python3
"""Summarize a run matrix from k6 summaries and PostgreSQL capture files."""

import argparse
from collections import defaultdict
import json
from pathlib import Path
import re
from statistics import median


def read(path, default=None):
    return json.loads(path.read_text()) if path.exists() else default


def wal_position(value):
    high, low = value.split("/")
    return (int(high, 16) << 32) | int(low, 16)


def byte_count(value):
    match = re.fullmatch(r"([0-9.]+)\s*(B|KiB|MiB|GiB)", value.strip())
    if not match:
        raise ValueError(f"Unexpected Docker memory value {value!r}")
    number, unit = match.groups()
    scale = {"B": 1, "KiB": 1024, "MiB": 1024**2, "GiB": 1024**3}
    return float(number) * scale[unit]


def resource_peaks(path):
    peaks = {}
    if path.exists():
        for line in path.read_text().splitlines():
            _, service, cpu, memory = line.split(",")
            previous = peaks.get(service, (0, 0))
            peaks[service] = (max(previous[0], float(cpu.rstrip("%"))),
                              max(previous[1], byte_count(memory.split(" / ")[0])))
    return peaks


def result(directory, minimum):
    summary = read(directory / "k6.json")
    metadata = read(directory / "run.json")
    fixture = read(directory / "fixture.json", {})
    failures = []
    insufficient = []
    if summary["phase"] != "measure":
        failures.append("phase")
    if summary["unexpected_failure_rate"] is None or summary["unexpected_failure_rate"] >= 0.001:
        failures.append("unexpected failures")
    if summary["dropped_iterations"]:
        failures.append("dropped iterations")
    if not read(directory / "correctness.json", {}).get("correctness_passed"):
        failures.append("correctness")
    if not fixture.get("snapshot_sha256"):
        failures.append("missing snapshot ID")
    if fixture.get("users") != 100000:
        failures.append("non-reference fixture")
    for op, stats in summary["operations"].items():
        if stats["samples"] < minimum:
            insufficient.append(op)
        elif stats["latency_ms"]["p(99)"] >= stats["target_ms"]:
            failures.append(f"{op} P99")
    if not summary["operations"]:
        failures.append("missing operations")
    before = read(directory / "db-before.json", {})
    after = read(directory / "db-after.json", {})
    wal = wal_position(after["lsn"]) - wal_position(before["lsn"]) if "lsn" in before and "lsn" in after else None
    mode = metadata["mode"] + (" (diagnostic)" if summary["diagnostics"] else "")
    return {
        "directory": directory, "mode": mode, "repeat": metadata["repeat"],
        "summary": summary, "snapshot": fixture.get("snapshot_sha256"),
        "failures": failures, "insufficient": insufficient,
        "wal": wal, "storage": read(directory / "feed-after.json", {}).get("bytes"),
        "resources": resource_peaks(directory / "resources.csv"),
    }


def spread(values, digits=1):
    if not values:
        return "—"
    fmt = lambda value: f"{value:,.{digits}f}"
    return f"{fmt(median(values))} [{fmt(min(values))}–{fmt(max(values))}]"


def mode_report(runs, repeats):
    grouped = defaultdict(list)
    for run in runs:
        grouped[run["summary"]["offered_rps"]].append(run)
    passing = []
    failed = []
    snapshots = {run["snapshot"] for run in runs}
    for rate, group in sorted(grouped.items()):
        reasons = sorted({reason for run in group for reason in run["failures"]})
        insufficient = sorted({op for run in group for op in run["insufficient"]})
        if len({run["repeat"] for run in group}) != repeats or len(group) != repeats:
            reasons.append(f"need {repeats} distinct repeats")
        if len(snapshots) != 1:
            reasons.append("snapshot mismatch")
        if len({(run["summary"]["seconds"], run["summary"]["seed"]) for run in group}) != 1:
            reasons.append("window or seed mismatch")
        if reasons:
            failed.append(rate)
        if not reasons and not insufficient:
            passing.append(rate)
        yield rate, group, reasons, insufficient
    cap = max(passing, default=None)
    if cap is not None:
        if passing == sorted(grouped):
            print(f"Maximum sustainable RPS is **at least {cap:,}** across this matrix.")
        else:
            print(f"Highest passing tested rate is **{cap:,} RPS**.")
    else:
        print("The matrix contains no passing load level.")
    if failed:
        print(f"First failed rate is **{min(failed):,} RPS**.")


def report(runs, repeats):
    by_workload = defaultdict(lambda: defaultdict(list))
    for run in runs:
        by_workload[run["summary"]["workload"]][run["mode"]].append(run)
    print("# ORM benchmark results\n")
    for workload, by_mode in sorted(by_workload.items()):
        for mode, group in sorted(by_mode.items()):
            print(f"## {workload} · {mode}\n")
            for rate, at_rate, reasons, insufficient in mode_report(group, repeats):
                print(f"### {rate:,} offered RPS\n")
                print(f"Achieved RPS median [range] {spread([r['summary']['achieved_rps'] for r in at_rate])}.")
                failed = [r["summary"]["unexpected_failure_rate"] for r in at_rate
                          if r["summary"]["unexpected_failure_rate"] is not None]
                dropped = [r["summary"]["dropped_iterations"] for r in at_rate]
                print(f"Unexpected failure % {spread([100 * rate for rate in failed], 3)}. Dropped iterations {spread(dropped, 0)}.")
                active = [r["summary"]["active_vus"]["max"] for r in at_rate if "max" in r["summary"]["active_vus"]]
                allocated = [r["summary"]["max_vus"]["max"] for r in at_rate if "max" in r["summary"]["max_vus"]]
                print(f"Sampled peak active VUs {spread(active, 0)}. Peak allocated VUs {spread(allocated, 0)}.")
                print(f"WAL bytes median [range] {spread([r['wal'] for r in at_rate if r['wal'] is not None], 0)}.")
                print(f"Feed bytes after the run median [range] {spread([r['storage'] for r in at_rate if r['storage'] is not None], 0)}.")
                delivery = [stats["avg"] for r in at_rate
                            if (stats := r["summary"].get("deliveries_per_post")) and "avg" in stats]
                if delivery:
                    print(f"Mean delivery rows per post across repeats {spread(delivery)}.")
                for service in ("app", "db"):
                    peaks = [r["resources"][service] for r in at_rate if service in r["resources"]]
                    if peaks:
                        cpu = spread([peak[0] for peak in peaks])
                        memory = spread([peak[1] / 1024**2 for peak in peaks])
                        print(f"Peak {service} CPU % {cpu}. Peak memory MiB {memory}.")
                if reasons:
                    print(f"Failed checks include {', '.join(reasons)}.")
                if insufficient:
                    print(f"Insufficient P99 samples for {', '.join(insufficient)}.")
                print("\n| Operation | Sample count | P50 ms | P95 ms | P99 ms | Target ms |")
                print("| --- | ---: | ---: | ---: | ---: | ---: |")
                for op, first in sorted(at_rate[0]["summary"]["operations"].items()):
                    stats = [r["summary"]["operations"][op] for r in at_rate]
                    cells = [spread([s["latency_ms"][f"p({p})"] for s in stats if f"p({p})" in s["latency_ms"]])
                             for p in (50, 95, 99)]
                    print(f"| {op} | {spread([s['samples'] for s in stats], 0)} | {' | '.join(cells)} | {first['target_ms']} |")
                if at_rate[0]["summary"]["diagnostics"]:
                    print("\n| Operation | Mean queries | P99 pool wait estimate µs |")
                    print("| --- | ---: | ---: |")
                    for op in sorted(at_rate[0]["summary"]["operations"]):
                        stats = [r["summary"]["operations"][op] for r in at_rate]
                        queries = [s["queries"]["avg"] for s in stats if "avg" in s["queries"]]
                        waits = [s["pool_wait_estimate_us"]["p(99)"] for s in stats
                                 if "p(99)" in s["pool_wait_estimate_us"]]
                        print(f"| {op} | {spread(queries)} | {spread(waits)} |")
                print()
            print()
    print("## Matched feed runs\n")
    print("| Workload | Offered RPS | Read / write achieved RPS | Read / write WAL bytes | Read / write feed bytes |")
    print("| --- | ---: | ---: | ---: | ---: |")
    paired_latency = []
    for workload, by_mode in sorted(by_workload.items()):
        read_runs = by_mode.get("read", [])
        write_runs = by_mode.get("write", [])
        key = lambda run: (run["summary"]["offered_rps"], run["summary"]["seconds"],
                           run["summary"]["seed"], run["snapshot"], run["repeat"])
        write_by_key = {key(run): run for run in write_runs}
        paired = defaultdict(list)
        for run in read_runs:
            if key(run) in write_by_key:
                paired[run["summary"]["offered_rps"]].append((run, write_by_key[key(run)]))
        for rate, matches in sorted(paired.items()):
            left, right = zip(*matches)
            paired_value = lambda get, digits: " / ".join(
                spread([get(run) for run in side if get(run) is not None], digits) for side in (left, right))
            rps = paired_value(lambda run: run["summary"]["achieved_rps"], 1)
            wal = paired_value(lambda run: run["wal"], 0)
            storage = paired_value(lambda run: run["storage"], 0)
            print(f"| {workload} | {rate:,} | {rps} | {wal} | {storage} |")
            for op in ("createPost", "getTimeline", "followUser", "unfollowUser", "deletePost"):
                def p99(run):
                    if op in run["insufficient"]:
                        return None
                    return run["summary"]["operations"].get(op, {}).get("latency_ms", {}).get("p(99)")

                if any(p99(run) is not None for run in left + right):
                    paired_latency.append((workload, rate, op, paired_value(p99, 1)))

    print("\n| Workload | Offered RPS | Operation | Read / write P99 ms |")
    print("| --- | ---: | --- | ---: |")
    for workload, rate, op, values in paired_latency:
        print(f"| {workload} | {rate:,} | {op} | {values} |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("matrix", type=Path, help="directory containing one subdirectory per run")
    parser.add_argument("--minimum-samples", type=int, default=1000)
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    runs = [result(path.parent, args.minimum_samples) for path in sorted(args.matrix.glob("*/k6.json"))]
    if not runs:
        parser.error("no run directories containing k6.json")
    report(runs, args.repeats)
