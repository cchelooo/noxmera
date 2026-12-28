"""What takes up space in the Windows EXE, from the linker's map: `cargo bloat` needs debug
symbols, and with this project's ThinLTO that takes more than 10 GB of memory.

    cargo rustc --locked --release -p noxmera-native --bin noxmera-native -- -C link-arg=/MAP:C:/full/path/noxmera.map
    python scripts/exe-size.py noxmera.map [noxmera-before.map]

Sizes are code only (.text), in MB. Names need `cargo install rustfilt`.
"""

import collections
import re
import shutil
import subprocess
import sys

LINE = re.compile(r"\s*0001:([0-9a-f]{8})\s+(\S+)\s+[0-9a-f]{16}\s+(.*)$")
SECTION = re.compile(r"\s*0001:([0-9a-f]{8})\s+([0-9a-f]+)H\s+\S+\s+CODE")


def read(path):
    """[(bytes, function, crate that compiled it)]"""
    found, end = {}, 0
    with open(path, encoding="utf-8", errors="replace") as lines:
        for line in lines:
            if match := SECTION.match(line):
                end = max(end, int(match[1], 16) + int(match[2], 16))
            elif match := LINE.match(line):
                # Identical functions are merged: the first name stands for all of them.
                found.setdefault(int(match[1], 16), (match[2], match[3].split()[-1]))
    starts = sorted(found)
    names = "\n".join(found[start][0] for start in starts)
    if shutil.which("rustfilt"):
        names = subprocess.run(
            ["rustfilt"], input=names, capture_output=True, text=True, encoding="utf-8", check=True
        ).stdout
    sizes = [after - start for start, after in zip(starts, starts[1:] + [end])]
    crates = [re.sub(r"[-.][0-9a-f]{8,}.*", "", found[start][1].split(":")[-1]) for start in starts]
    return list(zip(sizes, names.split("\n"), [crate.removeprefix("noxmera_native.") for crate in crates]))


def generic(name):
    """The function without its type arguments, so its copies add up."""
    name, kept, depth = re.sub(r"\.llvm\.\d+", "", name), "", 0
    for index, char in enumerate(name):
        if char == "<" and index:
            depth += 1
        elif char == ">" and depth and name[index - 1] != "-":
            depth -= 1
        elif not depth:
            kept += char
    return kept


def totals(functions):
    crates, repeated, copies = collections.Counter(), collections.Counter(), collections.Counter()
    for size, name, crate in functions:
        crates[crate] += size
        repeated[generic(name)] += size
        copies[generic(name)] += 1
    return crates, repeated, copies


def main():
    crates, repeated, copies = totals(read(sys.argv[1]))
    before = totals(read(sys.argv[2])) if len(sys.argv) > 2 else None

    def show(label, now, old, key, limit):
        print(f"\n{label}")
        for name, size in now.most_common(limit):
            change = f" {(size - old[name]) / 1e6:+7.2f}" if old is not None else ""
            print(f"{size / 1e6:7.2f}{change}  {key(name)}")

    total = sum(crates.values())
    change = f" ({(total - sum(before[0].values())) / 1e6:+.2f})" if before else ""
    print(f"Code: {total / 1e6:.2f} MB{change}")
    show("By the crate that compiled it", crates, before and before[0], str, 20)
    show("By function, adding up its copies", repeated, before and before[1], lambda n: f"x{copies[n]:<5} {n[:110]}", 40)


main()
