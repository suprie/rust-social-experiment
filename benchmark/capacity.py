#!/usr/bin/env python3
"""Sweep constant arrival rates on the 2,000-user benchmark fixture."""

import argparse
import os
from pathlib import Path
import subprocess
import sys

from report import CAPACITY_USERS, REFERENCE_OPERATIONS, REFERENCE_VARIANTS, comparability, read, result


ROOT = Path(__file__).resolve().parent.parent
# Reserve one delete pair for an iteration at the measurement boundary.
MAX_MIXED_REQUESTS = CAPACITY_USERS * 100 - 1


def positive_int(value):
    number = int(value)
    if number < 1:
        raise argparse.ArgumentTypeError("must be a positive integer")
    return number


def automatic_rates(rate, limit):
    while True:
        yield rate
        if rate == limit:
            return
        rate *= 2
        if limit is not None:
            rate = min(rate, limit)


def run_rate(args, rate, seconds):
    env = dict(os.environ, APP_VARIANT=args.variant, FEED_MODE=args.feed, FIXTURE_SIZE="capacity",
               WORKLOAD=args.workload, BENCH_DIAGNOSTICS="0", RATE=str(rate), REPEATS=str(args.repeats),
               WARM_SECONDS=str(args.warm_seconds), MEASURE_SECONDS=str(seconds),
               MINIMUM_SAMPLES=str(args.minimum_samples))
    if args.fixture_argon2_iterations is not None:
        env["FIXTURE_ARGON2_ITERATIONS"] = str(args.fixture_argon2_iterations)
    # Each rate needs a fresh Compose project.
    env.pop("BENCH_PROJECT", None)
    matrix = None
    command = [str(ROOT / "benchmark/rerun.sh"), "--conformance", "--release-network", args.variant]
    with subprocess.Popen(command, cwd=ROOT, env=env, stdout=subprocess.PIPE, text=True) as process:
        for line in process.stdout:
            print(line, end="", flush=True)
            if line.startswith("Artifacts: "):
                matrix = Path(line.removeprefix("Artifacts: ").strip())
        status = process.wait()

    if matrix is None or not (matrix / "report.md").is_file():
        reason = f"runner exited {status} without a report"
        if matrix is not None:
            reason += f" (see {matrix / 'compose.log'})"
        return [reason]

    reasons = set()
    runs = []
    expected_operations = {"login"} if args.workload == "login" else REFERENCE_OPERATIONS
    for metadata in sorted(matrix.glob("*/run.json")):
        try:
            if not (metadata.parent / "k6.json").is_file():
                warm = read(metadata.parent / "warm.json", {})
                if warm.get("dropped_iterations"):
                    reasons.add(f"warm-up dropped {warm['dropped_iterations']:,} iterations")
                if warm.get("unexpected_failure_rate", 0):
                    reasons.add("warm-up had unexpected responses")
            run = result(metadata.parent, args.minimum_samples)
        except (ValueError, KeyError, TypeError) as error:
            reasons.add(f"{metadata.parent.name}: {error}")
            continue
        runs.append(run)
        summary = run["summary"]
        if (run["variant"], run["mode"], run["fixture_users"], summary["workload"],
                summary["offered_rps"], summary["seconds"]) != (
                args.variant, args.feed, CAPACITY_USERS, args.workload, rate, seconds):
            reasons.add("unexpected run settings")
        if set(summary["operations"]) != expected_operations:
            reasons.add(f"missing or unexpected {args.workload} operations")
        reasons.update(run["failures"])
        if run["insufficient"]:
            reasons.add("too few successful samples for " + ", ".join(run["insufficient"]))

    if len(runs) != args.repeats or len({run["repeat"] for run in runs}) != args.repeats:
        reasons.add(f"expected {args.repeats} distinct measurement runs")
    if runs and any(run["snapshot"] != runs[0]["snapshot"] or comparability(run) != comparability(runs[0])
                    for run in runs[1:]):
        reasons.add("fixture or configuration differs across repeats")
    if status and not reasons:
        reasons.add(f"runner exited {status}")
    return sorted(reasons)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("rates", type=positive_int, nargs="*",
                        help="explicit increasing RPS targets (omit to double until a stage fails)")
    parser.add_argument("--start-rps", type=positive_int,
                        help="starting RPS for an automatic sweep (default: 200 mixed, 2 login)")
    parser.add_argument("--workload", choices=("mixed", "login"), default="mixed")
    parser.add_argument("--fixture-argon2-iterations", type=positive_int,
                        help="create or reuse a benchmark snapshot with this Argon2id iteration count")
    parser.add_argument("--variant", choices=REFERENCE_VARIANTS, default="axum-sqlx")
    parser.add_argument("--feed", choices=("read", "write"), default="read")
    parser.add_argument("--seconds", type=positive_int, default=60,
                        help="measurement seconds, shortened as needed for mixed traffic (default: 60)")
    parser.add_argument("--warm-seconds", type=positive_int, default=15, help="warm-up seconds (default: 15)")
    parser.add_argument("--repeats", type=positive_int, default=1, help="fresh runs per rate (default: 1)")
    parser.add_argument("--minimum-samples", type=positive_int, default=100,
                        help="successful samples required per operation (default: 100)")
    args = parser.parse_args()
    if args.rates != sorted(set(args.rates)):
        parser.error("pass distinct rates in increasing order")
    automatic = not args.rates
    if args.start_rps is not None and not automatic:
        parser.error("--start-rps applies when no explicit rates are given")
    mixed = args.workload == "mixed"
    limit = MAX_MIXED_REQUESTS if mixed else None
    first_rate = (args.start_rps or (200 if mixed else 2)) if automatic else args.rates[0]
    if mixed and automatic and first_rate > MAX_MIXED_REQUESTS:
        parser.error(f"the fixture supports at most {MAX_MIXED_REQUESTS:,} requests in one measurement")
    if mixed and not automatic and args.rates[-1] * args.seconds > MAX_MIXED_REQUESTS:
        parser.error(f"the {CAPACITY_USERS:,}-user fixture runs out of delete targets at "
                     f"{args.rates[-1]} RPS for {args.seconds} seconds. Shorten --seconds or lower the highest rate.")

    def duration(rate):
        return min(args.seconds, MAX_MIXED_REQUESTS // rate) if mixed else args.seconds

    sample_stride = 100 if mixed else 1
    if first_rate * duration(first_rate) // sample_stride < args.minimum_samples:
        parser.error("the lowest rate schedules too few requests per operation to meet --minimum-samples. "
                     "Increase --seconds or use fewer samples for an exploratory run.")

    highest = None
    status = 0
    print(f"Capacity sweep: {args.workload}, {CAPACITY_USERS:,} users, {args.variant}, {args.feed} feed", flush=True)
    rates = automatic_rates(first_rate, limit) if automatic else args.rates
    for rate in rates:
        seconds = duration(rate)
        if rate * seconds // sample_stride < args.minimum_samples:
            print(f"Skipping {rate:,} RPS: a {seconds}-second window schedules too few deletes.", flush=True)
            continue
        print(f"\n=== Testing {rate:,} RPS for {seconds} seconds ===", flush=True)
        reasons = run_rate(args, rate, seconds)
        if reasons:
            print(f"{rate:,} RPS did not pass: {'; '.join(reasons)}.")
            status = 1
            break
        highest = rate, seconds
        print(f"{rate:,} RPS passed.", flush=True)
    else:
        if automatic:
            print("Reached the fixture's request limit before observing a failed stage.")
            status = 2

    if highest is None:
        print("No tested rate passed.")
    else:
        rate, seconds = highest
        print(f"Highest passing tested rate: {rate:,} RPS for {seconds} seconds "
              f"on the {CAPACITY_USERS:,}-user fixture.")
    return status


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(130)
