#!/usr/bin/env python3
"""Summarize a run matrix from k6 summaries and PostgreSQL capture files."""

import argparse
from collections import defaultdict
from itertools import combinations
import json
from pathlib import Path
import re
from statistics import median


REFERENCE_VARIANTS = ("laravel-orm", "laravel-sqlx", "axum-sqlx")
CAPACITY_USERS = 2000
REFERENCE_OPERATIONS = {
    "getTimeline", "getPost", "getUser", "listUserPosts", "listFollowers", "listFollowing",
    "listComments", "followUser", "unfollowUser", "likePost", "unlikePost", "createPost",
    "createComment", "deletePost", "deleteComment",
}


def read(path, default=None):
    if not path.exists():
        return default
    try:
        return json.loads(path.read_text())
    except json.JSONDecodeError as error:
        raise ValueError(f"{path.name}: {error.msg}") from error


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


def has_vu_capacity(summary):
    scenarios = summary.get("vus_by_scenario")
    return isinstance(scenarios, dict) and bool(scenarios) and all(
        isinstance(config, dict)
        and isinstance(config.get("preallocated"), int)
        and isinstance(config.get("max"), int)
        and 0 < config["preallocated"] <= config["max"]
        for config in scenarios.values()
    )


def result(directory, minimum):
    summary = read(directory / "k6.json")
    metadata = read(directory / "run.json")
    if summary is None or metadata is None:
        raise ValueError("missing k6.json or run.json")
    fixture = read(directory / "fixture.json", {})
    failures = []
    for name, phase in (("exit-status", "runner"), ("measurement-exit-status", "measurement")):
        status = directory / name
        if status.exists() and (code := status.read_text().strip()) != "0":
            failures.append(f"{phase} exited {code}")
    insufficient = []
    if summary["phase"] != "measure":
        failures.append("phase")
    if summary["unexpected_failure_rate"] is None or summary["unexpected_failure_rate"] >= 0.001:
        failures.append("unexpected failures")
    if summary["dropped_iterations"]:
        failures.append("dropped iterations")
    if not has_vu_capacity(summary):
        failures.append("missing measurement VU capacity")
    warm = read(directory / "warm.json", {})
    if not warm:
        failures.append("missing warm-up")
    else:
        if not has_vu_capacity(warm):
            failures.append("missing warm-up VU capacity")
        if warm.get("dropped_iterations") or warm.get("unexpected_failure_rate") != 0:
            failures.append("warm-up failed")
        if warm.get("phase") != "warm" or any(
            warm.get(key) != summary.get(key) for key in ("workload", "seed", "offered_rps", "diagnostics")
        ):
            failures.append("warm-up configuration mismatch")
    if summary.get("completed", 0) < summary["offered_rps"] * summary["seconds"]:
        failures.append("incomplete offered workload")
    limits_before = read(directory / "limits-before.json")
    limits_after = read(directory / "limits-after.json")
    resources = resource_peaks(directory / "resources.csv")
    if not limits_before or limits_before != limits_after:
        failures.append("missing or changed container limits and state")
    if resources.keys() != {"app", "db"}:
        failures.append("missing resource samples")
    if summary["diagnostics"]:
        failures.append("diagnostics enabled")
    if metadata.get("pool_cap") is None:
        failures.append("missing pool configuration")
    correctness = read(directory / "correctness.json")
    if correctness is None:
        failures.append("missing correctness evidence (correctness.json)")
    elif not correctness.get("correctness_passed"):
        failures.append("correctness checks did not pass")
    if not fixture.get("snapshot_sha256"):
        failures.append("missing snapshot ID")
    users = fixture.get("users")
    if users not in (CAPACITY_USERS, 25000, 100000):
        failures.append("non-comparison fixture")
    if users == 25000 and summary["workload"] == "mixed":
        if len(fixture.get("delete_post_ids", [])) != 1001 or not read(directory / "delete-fanout.json"):
            failures.append("missing comparison delete-target evidence")
    for op, stats in summary["operations"].items():
        if stats["samples"] < minimum:
            insufficient.append(op)
        elif stats["latency_ms"].get("p(99)", float("inf")) >= stats["target_ms"]:
            failures.append(f"{op} P99")
    if not summary["operations"]:
        failures.append("missing operations")
    before = read(directory / "db-before.json", {})
    after = read(directory / "db-after.json", {})
    wal = wal_position(after["lsn"]) - wal_position(before["lsn"]) if "lsn" in before and "lsn" in after else None
    if not before or not after:
        failures.append("missing database captures")
    if "connections" not in before or "connections" not in after:
        failures.append("missing connection observations")
    connection_counts = [sum(group["connections"] for group in capture.get("connections", []))
                         for capture in (before, after) if "connections" in capture]
    if connection_counts and max(connection_counts) > (metadata.get("pool_cap") or 0):
        failures.append("observed connection count exceeds pool cap")
    successful = summary.get("successful", sum(op["samples"] for op in summary["operations"].values()))
    generator = directory / "k6-version.txt"
    host = read(directory.parent / "docker-host.json")
    mode = metadata["mode"] + (" (diagnostic)" if summary["diagnostics"] else "")
    images = {k: v.get("image") for k, v in (limits_before or {}).items()}
    image_evidence = read(directory.parent / f"app-image-{metadata.get('variant')}.json", {})
    app_content = image_evidence.get("content") if image_evidence.get("id") == images.get("app") else None
    return {
        "directory": directory, "variant": metadata.get("variant", "unknown"), "mode": mode,
        "repeat": metadata["repeat"], "pool": metadata.get("pool_cap"), "warm": warm,
        "limits": {k: (v["nanocpus"], v["memory"]) for k, v in (limits_before or {}).items()},
        "images": images, "app_image_content": app_content,
        "successful_rps": successful / summary["seconds"], "connections": connection_counts,
        "generator": generator.read_text().strip() if generator.exists() else None, "host": host,
        "db_settings": {key: value for key, value in before.items()
                        if key not in {"lsn", "database", "connections"}},
        "summary": summary, "snapshot": fixture.get("snapshot_sha256"), "fixture_users": users,
        "failures": failures, "insufficient": insufficient,
        "wal": wal, "storage": read(directory / "feed-after.json", {}).get("bytes"),
        "resources": resources,
    }


def spread(values, digits=1):
    if not values:
        return "—"
    fmt = lambda value: f"{value:,.{digits}f}"
    return f"{fmt(median(values))} [{fmt(min(values))}–{fmt(max(values))}]"


def comparability(run):
    summary, warm = run["summary"], run["warm"]
    return (summary["seconds"], summary["seed"], summary.get("vus_by_scenario"),
            warm.get("seconds"), warm.get("read_only_warm"), warm.get("vus_by_scenario"),
            warm.get("offered_rps"), warm.get("seed"), run["pool"], run["limits"], run["host"],
            run["db_settings"], run["generator"])


def reference_coverage(runs, repeats):
    print("\n## Reference matrix acceptance at 100 RPS\n")
    candidates = defaultdict(list)
    for run in runs:
        if run["fixture_users"] == 100000 and run["summary"]["workload"] == "mixed" and run["summary"]["offered_rps"] == 100:
            candidates[run["variant"], run["mode"]].append(run)

    required_limits = {"app": (10**9, 2 * 1024**3), "db": (2 * 10**9, 4 * 1024**3)}
    eligible = []
    target = set(range(1, repeats + 1))
    complete = True
    for feed in ("read", "write"):
        for variant in REFERENCE_VARIANTS:
            slots = defaultdict(list)
            for run in candidates[variant, feed]:
                slots[run["repeat"]].append(run)
            issues = [f"unexpected repeat {repeat}" for repeat in sorted(set(slots) - target)]
            for repeat in sorted(target):
                found = slots[repeat]
                if len(found) != 1:
                    issues.append(f"repeat {repeat} has {len(found)} captures")
                    continue
                run, = found
                summary, warm = run["summary"], run["warm"]
                failures = list(run["failures"])
                if run["insufficient"] or any(op["samples"] < 1000 for op in summary["operations"].values()):
                    failures.append("insufficient P99 samples")
                if set(summary["operations"]) != REFERENCE_OPERATIONS:
                    failures.append("mixed operation coverage differs")
                if (summary["seconds"], warm.get("seconds"), warm.get("read_only_warm")) != (1200, 120, True):
                    failures.append("reference phase settings differ")
                if run["limits"] != required_limits:
                    failures.append("reference resource caps differ")
                if not all(run["images"].get(service) for service in required_limits):
                    failures.append("missing container image IDs")
                if not run["host"] or not run["generator"]:
                    failures.append("missing Docker host or k6 version")
                points = run["directory"] / "k6-points.json.gz"
                if not points.is_file() or points.stat().st_size == 0:
                    failures.append("missing raw k6 points")
                if failures:
                    issues.append(f"repeat {repeat} failed checks ({', '.join(failures)})")
                else:
                    eligible.append(run)
            if issues:
                complete = False
            detail = ". ".join(issues) + "." if issues else "All required repeats passed."
            print(f"- {variant}, {feed} feed. {detail}")

    keys = {(run["snapshot"], json.dumps(comparability(run), sort_keys=True)) for run in eligible}
    if len(keys) > 1:
        complete = False
        print("- Eligible captures use different fixtures or run settings.")
    if len({run["images"]["db"] for run in eligible}) > 1:
        complete = False
        print("- Eligible captures use different PostgreSQL images.")
    for variant in REFERENCE_VARIANTS:
        images = {run["images"]["app"] for run in eligible if run["variant"] == variant}
        if len(images) > 1:
            complete = False
            print(f"- {variant} used different app images across eligible captures.")
    print(f"\nEligible captures {len(eligible)}/{len(REFERENCE_VARIANTS) * 2 * repeats}.")
    print("Reference matrix passed." if complete else "Reference matrix is incomplete or failed eligibility checks.")
    return complete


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
        if len({json.dumps(comparability(run), sort_keys=True) for run in group}) != 1:
            reasons.append("run configuration mismatch")
        if reasons:
            failed.append(rate)
        if not reasons and not insufficient:
            passing.append(rate)
        yield rate, group, reasons, insufficient
    cap = max(passing, default=None)
    if cap is not None:
        if passing == sorted(grouped):
            print(f"All tested load levels passed through **{cap:,} RPS**.")
        else:
            print(f"Highest passing tested rate is **{cap:,} RPS**.")
    else:
        print("No tested load level met the report's acceptance criteria.")
    if failed:
        print(f"Lowest rate with failed acceptance checks is **{min(failed):,} RPS**.")


def variant_comparison(by_workload, repeats):
    print("## Matched implementation runs\n")
    print("| Workload | Feed | Offered RPS | Operation | Implementations | P99 ms median [range] |")
    print("| --- | --- | ---: | --- | --- | --- |")
    for workload, by_mode in sorted(by_workload.items()):
        for mode in ("read", "write"):
            available = {}
            for (variant, feed), runs in by_mode.items():
                if feed != mode or variant == "unknown":
                    continue
                for run in runs:
                    if run["failures"] or run["insufficient"]:
                        continue
                    key = (variant, run["summary"]["offered_rps"])
                    available.setdefault(key, []).append(run)
            for rate in sorted({rate for _, rate in available}):
                groups = {variant: group for (variant, offered), group in available.items()
                          if offered == rate and len(group) == repeats}
                for left, right in combinations(sorted(groups), 2):
                    a, b = groups[left], groups[right]
                    match = lambda run: (run["snapshot"], json.dumps(comparability(run), sort_keys=True))
                    if len({match(run) for run in a + b}) != 1:
                        continue
                    if len({run["repeat"] for run in a + b}) != repeats or any(
                        len({run["repeat"] for run in side}) != repeats for side in (a, b)
                    ):
                        continue
                    operations = set.intersection(*(set(run["summary"]["operations"]) for run in a + b))
                    for op in sorted(operations):
                        values = [spread([run["summary"]["operations"][op]["latency_ms"]["p(99)"]
                                          for run in side], 2) for side in (a, b)]
                        print(f"| {workload} | {mode} | {rate:,} | {op} | {left} / {right} | {' / '.join(values)} |")
    print()


def report(runs, repeats):
    by_workload = defaultdict(lambda: defaultdict(list))
    for run in runs:
        by_workload[run["summary"]["workload"]][(run["variant"], run["mode"])].append(run)
    print("# API benchmark results\n")
    for workload, by_mode in sorted(by_workload.items()):
        for (variant, mode), group in sorted(by_mode.items()):
            print(f"## {workload} · {variant} · {mode}\n")
            for rate, at_rate, reasons, insufficient in mode_report(group, repeats):
                print(f"### {rate:,} offered RPS\n")
                print(f"Achieved RPS median [range] {spread([r['summary']['achieved_rps'] for r in at_rate])}.")
                print(f"Successful RPS median [range] {spread([r['successful_rps'] for r in at_rate])}.")
                connections = [max(r["connections"]) for r in at_rate if r["connections"]]
                print(f"Observed app database connections before/after {spread(connections, 0)}.")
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
                    stats = [run["summary"]["operations"][op] for run in at_rate
                             if op in run["summary"]["operations"]]
                    cells = [
                        spread([stat["latency_ms"][f"p({p})"] for stat in stats
                                if f"p({p})" in stat["latency_ms"] and (p != 99 or op not in insufficient)])
                        for p in (50, 95, 99)
                    ]
                    print(f"| {op} | {spread([s['samples'] for s in stats], 0)} | {' | '.join(cells)} | {first['target_ms']} |")
                if at_rate[0]["summary"]["diagnostics"]:
                    print("\n| Operation | Mean queries | P99 pool wait estimate µs |")
                    print("| --- | ---: | ---: |")
                    for op in sorted(at_rate[0]["summary"]["operations"]):
                        stats = [r["summary"]["operations"][op] for r in at_rate if op in r["summary"]["operations"]]
                        queries = [s["queries"]["avg"] for s in stats if "avg" in s["queries"]]
                        waits = [s["pool_wait_estimate_us"]["p(99)"] for s in stats
                                 if "p(99)" in s["pool_wait_estimate_us"]]
                        print(f"| {op} | {spread(queries)} | {spread(waits)} |")
                print()
            print()
    variant_comparison(by_workload, repeats)
    print("## Matched feed runs\n")
    print("| Workload | Offered RPS | Read / write achieved RPS | Read / write WAL bytes | Read / write feed bytes |")
    print("| --- | ---: | ---: | ---: | ---: |")
    paired_latency = []
    series = ((workload, variant, groups) for workload, groups in sorted(by_workload.items())
              for variant in sorted({variant for variant, _ in groups}))
    for workload, variant, by_mode in series:
        workload = f"{workload} · {variant}"
        read_runs = by_mode.get((variant, "read"), [])
        write_runs = by_mode.get((variant, "write"), [])
        key = lambda run: (run["summary"]["offered_rps"], run["summary"]["seconds"],
                           json.dumps(comparability(run), sort_keys=True), run["snapshot"], run["repeat"])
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


def fixture_comparison(runs):
    pairs = defaultdict(dict)
    for run in runs:
        if run["fixture_users"] not in (25000, 100000) or run["failures"] or run["insufficient"]:
            continue
        summary = run["summary"]
        key = (
            summary["workload"], run["mode"], summary["offered_rps"], run["variant"], run["repeat"],
            json.dumps(comparability(run), sort_keys=True), run["images"].get("db"),
            json.dumps(run["app_image_content"] or run["images"].get("app"), sort_keys=True),
        )
        pairs[key].setdefault(run["fixture_users"], []).append(run)

    latencies = defaultdict(list)
    for key, sizes in pairs.items():
        if len(sizes.get(25000, [])) != 1 or len(sizes.get(100000, [])) != 1:
            continue
        reference = sizes[100000][0]["summary"]["operations"]
        comparison = sizes[25000][0]["summary"]["operations"]
        for operation in sorted(reference.keys() & comparison.keys()):
            before = reference[operation]["latency_ms"]["p(99)"]
            after = comparison[operation]["latency_ms"]["p(99)"]
            latencies[(*key[:4], operation)].append((before, after))

    print("\n## Paired Fixture Sizes\n")
    if not latencies:
        print("No eligible pairs with matching run settings and image content.")
        return
    print("| Workload | Feed | Offered RPS | Implementation | Operation | Pairs | 100,000 / 25,000 P99 ms | Median paired change |")
    print("| --- | --- | ---: | --- | --- | ---: | --- | ---: |")
    for (workload, feed, rate, variant, operation), samples in sorted(latencies.items()):
        reference, comparison = zip(*samples)
        changes = [100 * (after / before - 1) for before, after in samples if before > 0]
        change = f"{median(changes):+.1f}%" if changes else "—"
        print(f"| {workload} | {feed} | {rate:,} | {variant} | {operation} | {len(samples)} | "
              f"{spread(reference, 2)} / {spread(comparison, 2)} | {change} |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("matrix", type=Path, nargs="+",
                        help="matrix directories or individual run directories")
    parser.add_argument("--minimum-samples", type=int, default=1000)
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--require-reference", action="store_true",
                        help="exit nonzero unless all three implementations and both feeds pass the 100 RPS matrix")
    args = parser.parse_args()
    if args.minimum_samples < 1 or args.repeats < 1:
        parser.error("minimum samples and repeats must be positive")
    directories = set()
    for source in args.matrix:
        source = source.resolve()
        for name in ("run.json", "k6.json"):
            if (source / name).is_file():
                directories.add(source)
            else:
                directories.update(path.parent for path in source.glob(f"*/{name}"))
    if not directories:
        parser.error("no run directories containing run.json or k6.json")
    runs = []
    missing = []
    for directory in sorted(directories):
        try:
            runs.append(result(directory, args.minimum_samples))
        except (ValueError, KeyError, TypeError) as error:
            missing.append((f"{directory.parent.name}/{directory.name}", str(error)))
    by_size = defaultdict(list)
    for run in runs:
        by_size[run["fixture_users"]].append(run)
    for users, cohort in sorted(by_size.items(), key=lambda item: item[0] or 0):
        if len(by_size) > 1:
            print(f"\n## Fixture size {users if users is not None else 'unknown'}\n")
        report(cohort, args.repeats)
    if 25000 in by_size and 100000 in by_size:
        fixture_comparison(runs)
    if missing:
        print("\n## Incomplete runs\n")
        for name, error in missing:
            print(f"- `{name}` has missing or unreadable evidence ({error}).")
    if args.require_reference and not reference_coverage(runs, args.repeats):
        raise SystemExit(1)
