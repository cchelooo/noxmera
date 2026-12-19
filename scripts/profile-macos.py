#!/usr/bin/env python3
"""Sample a running release launcher; RSS and physical footprint are separate metrics."""
import argparse
import datetime
import json
import platform
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def inventory():
    lines = subprocess.check_output(["/bin/ps", "-axo", "pid=,rss=,comm="], text=True).splitlines()
    return {int(pid): {"rss_bytes": int(rss) * 1024, "executable": executable}
            for pid, rss, executable in (line.strip().split(None, 2) for line in lines)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pids", nargs="*", type=int, help="Defaults to running noxmera-native processes")
    parser.add_argument("--samples", type=int, default=5)
    parser.add_argument("--interval", type=float, default=1.0, help="Seconds between samples")
    parser.add_argument("--scenario", default="manual")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("This profiler requires macOS ps and footprint.")
    if not 1 <= args.samples <= 3600 or not 0 <= args.interval <= 60:
        parser.error("Use 1..3600 samples and an interval of 0..60 seconds.")
    processes = inventory()
    pids = args.pids or [pid for pid, row in processes.items()
                        if Path(row["executable"]).name == "noxmera-native"]
    if not pids or any(pid <= 0 or pid not in processes for pid in pids):
        parser.error("Open the release app first, or pass valid running PIDs.")
    samples = []
    with tempfile.TemporaryDirectory(prefix="noxmera-profile-") as temporary:
        json_path = Path(temporary) / "footprint.json"
        for number in range(args.samples):
            processes = inventory()
            command = ["/usr/bin/footprint"]
            for pid in pids:
                command.extend(["-p", str(pid)])
            subprocess.run(command + ["--noCategories", "-j", str(json_path)],
                           check=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
            raw = json.loads(json_path.read_text())
            rows = [{"pid": row["pid"], "name": row["name"],
                     "footprint_bytes": row["footprint"],
                     "rss_bytes": processes[row["pid"]]["rss_bytes"],
                     "lifetime_peak_bytes": row.get("auxiliary", {}).get("phys_footprint_peak")}
                    for row in raw["processes"]]
            if set(row["pid"] for row in rows) != set(pids):
                raise SystemExit("A selected process exited; incomplete samples were discarded.")
            samples.append({"utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
                            "processes": rows,
                            "footprint_bytes": sum(row["footprint_bytes"] for row in rows),
                            "rss_bytes": sum(row["rss_bytes"] for row in rows)})
            if number + 1 < args.samples:
                time.sleep(args.interval)
    summary = {}
    for metric in ("footprint_bytes", "rss_bytes"):
        values = [sample[metric] / 1048576 for sample in samples]
        summary[metric.removesuffix("_bytes") + "_mib"] = {
            "min": round(min(values), 2), "median": round(statistics.median(values), 2),
            "max_observed": round(max(values), 2)}
    # Per-process lifetime high-water marks are not simultaneous for multiple PIDs.
    if len(pids) == 1:
        peaks = [sample["processes"][0]["lifetime_peak_bytes"] for sample in samples]
        peaks = [value for value in peaks if value is not None]
        if peaks:
            summary["lifetime_peak_mib"] = round(max(peaks) / 1048576, 2)
    result = {"machine": platform.machine(), "os": platform.platform(), "scenario": args.scenario, "scope": "selected-processes", "pids": pids,
              "samples": samples, "summary": summary,
              "note": "Sampled max is not a continuous peak. Lifetime peak includes earlier activity. Excludes Minecraft and system services."}
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(result, indent=2) + "\n")
    print(json.dumps({"scenario": args.scenario, "samples": len(samples), **summary}, indent=2))


if __name__ == "__main__":
    main()
