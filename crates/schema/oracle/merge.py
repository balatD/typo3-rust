#!/usr/bin/env python3
"""Stores the recordings of the servers once per system.

`Build/Scripts/rustFunctionalOracle.sh -d mariadb,mysql,postgres crates/schema/oracle/<Name>OracleTest.php`
leaves `<fixture>.server.json` below `var/recordings/<system>-<version>/`. This script writes
`crates/schema/tests/fixtures/<fixture>.<system>.json`: every case with its input and, under
"recorded", each different result once with the "versions" it was recorded on. A "pool" has the
values of all servers by their hash; the statements of its updates go there, too.

Usage: crates/schema/oracle/merge.py [<directory of the recordings>]
"""

import glob
import hashlib
import json
import os
import sys

INPUT = ("sql", "tca", "name", "before", "rows", "after", "from", "to")
root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
recordings = sys.argv[1] if len(sys.argv) > 1 else os.path.join(root, "var/recordings")
fixtures = "crates/schema/tests/fixtures"


def key(value, pool):
    """The key of a value in the pool, which stores each value once."""
    name = hashlib.md5(json.dumps(value, ensure_ascii=False).encode()).hexdigest()[:12]
    pool[name] = value
    return name


def pooled(case, pool):
    """Updates repeat the statements of whole databases: they go to the pool like those of the sets."""
    case = dict(case)
    if case.get("statements") and isinstance(case["statements"][0], list):
        case["statements"] = [key(statement, pool) for statement in case["statements"]]
    if "suggestions" in case:
        case["suggestions"] = [
            {
                name: {hash: key(value, pool) if isinstance(value, str) else value for hash, value in entries.items()}
                if isinstance(entries, dict)
                else entries
                for name, entries in part.items()
            }
            for part in case["suggestions"]
        ]
    return case


def version_key(version):
    return [int(part) for part in version.split(".")]


merged = {}
for path in sorted(glob.glob(os.path.join(recordings, "*", fixtures, "*.server.json"))):
    with open(path, encoding="utf-8") as file:
        recording = json.load(file)
    name = os.path.basename(path).replace(".server.json", "." + recording["system"] + ".json")
    target = merged.setdefault(name, {"versions": [], "defaultTableOptions": recording["defaultTableOptions"]})
    if target["defaultTableOptions"] != recording["defaultTableOptions"]:
        sys.exit(path + ": other default table options")
    target["versions"].append(recording["version"])
    pool = recording["data"].get("pool")
    for group, cases in recording["data"].items():
        if group == "pool":
            target.setdefault(group, {}).update(cases)
            continue
        if pool is not None:
            cases = [pooled(case, target.setdefault("pool", {})) for case in cases]
        known = target.setdefault(group, [])
        for index, case in enumerate(cases):
            given = {key: value for key, value in case.items() if key in INPUT}
            result = {key: value for key, value in case.items() if key not in INPUT}
            if index == len(known):
                known.append({**given, "recorded": []})
            if {key: value for key, value in known[index].items() if key != "recorded"} != given:
                sys.exit(path + ": case %d of %s has another input" % (index, group))
            for entry in known[index]["recorded"]:
                if {key: value for key, value in entry.items() if key != "versions"} == result:
                    entry["versions"].append(recording["version"])
                    break
            else:
                known[index]["recorded"].append({"versions": [recording["version"]], **result})

for name, target in merged.items():
    target["versions"].sort(key=version_key)
    for group, cases in target.items():
        for case in cases if group not in ("pool", "versions", "defaultTableOptions") else []:
            for entry in case["recorded"]:
                entry["versions"].sort(key=version_key)
    with open(os.path.join(root, fixtures, name), "w", encoding="utf-8") as file:
        json.dump(target, file, ensure_ascii=False, separators=(",", ":"))
        file.write("\n")
    print(name, " ".join(target["versions"]))
