#!/usr/bin/env python3
"""Compares the recordings of the functional oracles on other database systems with the
SQLite recording and stores what differs.

Usage:
  Build/Scripts/rustRecordingDifferences.py report [<fixture>...]
  Build/Scripts/rustRecordingDifferences.py store [<fixture>...]
  Build/Scripts/rustRecordingDifferences.py schemas [<fixtures directory>...]

A fixture is a path like crates/backend/tests/fixtures/backend-login.json; without one, all
recordings below var/recordings/ are taken. The recordings come from
`Build/Scripts/rustFunctionalOracle.sh -d sqlite,mariadb,mysql,postgres`, which has to record
SQLite in the same run: file times and paths of the checkout are part of a recording.

Two recordings of the same system are never equal: tokens, hashes of passwords and the clock
differ. Such values are recognized where the two sides differ at the same place and both
values have the same shape; "report" lists how many of each shape were set aside. Everything
else is a difference of the system. "store" writes <fixture>.systems.json beside the fixture:
the servers the recording was made on and, as changes of the SQLite recording, what groups of
servers answer differently. The values set aside are those of the SQLite recording there, so a wrong
guess shows as a failing replay on that system, never as a weaker comparison.
"""

import base64
import calendar
import collections
import difflib
import hashlib
import json
import os
import re
import sys
import time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
RECORDINGS = os.path.join(ROOT, "var", "recordings")
SERVERS = ["mariadb-10.4", "mariadb-11.8", "mysql-8.0", "mysql-8.4", "postgres-10", "postgres-18"]

# Random values with a shape of their own, as the replays number them.
SHAPES = [
    ("argon2", r"\$argon2id?\$v=19\$m=\d+,t=\d+,p=\d+\$(?:\\*[A-Za-z0-9+/])+\$(?:\\*[A-Za-z0-9+/])+"),
    ("bcrypt", r"\$2[abxy]\$\d\d\$[./A-Za-z0-9]{53}"),
    ("crypt", r"\$(?:P|H|1|5|6)\$[./A-Za-z0-9$=]{20,}"),
    ("pbkdf2", r"\$pbkdf2-sha256\$\d+\$[./A-Za-z0-9]+\$[./A-Za-z0-9]+"),
    ("jwt", r"eyJ[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*"),
    ("nonce", r"(?:__Secure-)?typo3nonce_[A-Za-z0-9_-]{22}"),
    ("uuid", r"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}"),
    ("recovery_codes", r"\b\d{8}(?:(?:\s|\\n)\d{8}){7}\b"),
    ("qr_code", r'fill-rule=\\?"evenodd\\?" d=\\?"[MLZ0-9 ]{2000,}'),
    ("uniqid", r"[0-9a-f]{14}\.[0-9]{8}|\bNEW[0-9a-f]{13}[0-9]{9}"),
    ("correlation", r"\b[0-9]{4}\$[A-Za-z0-9_-]{32}:"),
    # the record a correlation id is about: a hash, but not a random one
    ("subject", r"(?<=\$[A-Za-z0-9_-]{32}:)[0-9a-f]{32}"),
    ("random", r"(?<![A-Za-z0-9_-])(?=[A-Za-z0-9]*[_-])(?=[a-z0-9_-]*[A-Z])[A-Za-z0-9_-]{32}(?![A-Za-z0-9_-])"),
    # seconds until a session ends: they depend on how long the recording took
    ("remaining", r'(?<=expires_in":)[0-9]+|(?<=expires_in\\":)[0-9]+|(?<=[Mm]ax-[Aa]ge=)[0-9]+|(?<=s-maxage=)[0-9]+'),
    # not the lines of a table
    ("base64", r"(?=[+/_-]*[A-Za-z0-9])[A-Za-z0-9+/_-]{43,}={0,2}"),
]
SHAPE = re.compile("|".join("(?P<%s>%s)" % shape for shape in SHAPES))
TOKEN = re.compile(r"[A-Za-z0-9]+|[^A-Za-z0-9]")
HEX = re.compile(r"[0-9a-f]{13,}\Z")
MIXED = re.compile(r"(?=.*[0-9])(?=.*[A-Za-z])[A-Za-z0-9]{16,}\Z")
SECRET = re.compile(r"[A-Z2-7]{32}\Z")
DIGITS = re.compile(r"[0-9]+\Z")


MOMENT = re.compile(
    r"(?<!\d)(?P<d2>\d{2})(?P<mo2>\d{2})(?P<y2>\d{2})-(?P<h2>\d{2})(?P<mi2>\d{2})(?!\d)"
    r"|(?P<a>\d{2,4})-(?P<mo>\d{2})-(?P<c>\d{2,4})(?:[ T](?P<h>\d{2}):(?P<mi>\d{2})(?::(?P<s>\d{2}))?)?"
    r"|(?P<h3>\d{2}):(?P<mi3>\d{2})(?::(?P<s3>\d{2}))?"
)


def moment(tokens, index):
    """The date or time the token at `index` is a part of: whether it has a date and a time,
    and the seconds it can mean (year-month-day or day-month-year)."""
    start = max(0, index - 12)
    offset = sum(len(token) for token in tokens[start:index])
    window = "".join(tokens[start:index + 13])
    for found in MOMENT.finditer(window):
        if found.start() <= offset < found.end():
            break
    else:
        return None
    # the text of the date and the place of the token in it
    place = found.group(), len(TOKEN.findall(window[found.start():offset]))
    part = found.groupdict()
    if part["h3"]:
        return False, True, [int(part["h3"]) * 3600 + int(part["mi3"]) * 60 + int(part["s3"] or 0)], place
    if part["d2"]:
        dates = [(2000 + int(part["y2"]), int(part["mo2"]), int(part["d2"]))]
        time = int(part["h2"]) * 3600 + int(part["mi2"]) * 60
    else:
        first, month, last = part["a"], int(part["mo"]), part["c"]
        if len(first) == 4:
            dates = [(int(first), month, int(last))]
        elif len(last) == 4:
            dates = [(int(last), month, int(first))]
        else:
            dates = [(2000 + int(first), month, int(last)), (2000 + int(last), month, int(first))]
        time = int(part["h"] or 0) * 3600 + int(part["mi"] or 0) * 60 + int(part["s"] or 0)
    seconds = []
    for year, month, day in dates:
        try:
            seconds.append(calendar.timegm((year, month, day, 0, 0, 0)) + time)
        except (ValueError, OverflowError):
            pass
    return True, bool(part["h"] or part["h2"]), seconds, place


def comparable(a, b):
    """Whether two tokens are the same or may be the same thing with another random value."""
    if a == b:
        return True
    if a[:1] == "\0" or b[:1] == "\0":
        return a.split("\0")[1:2] == b.split("\0")[1:2]
    return len(a) == len(b) and len(a) >= 10 and a.isalnum() and b.isalnum()


def scrambled(text):
    """Whether a long text can be one random or encoded value: not a short one with a
    slash, which is a path. Both recordings must take the same text apart in the same way,
    so nothing of its content counts."""
    return "/" not in text or len(text) >= 200


def tokens(text):
    """The text as tokens, a shaped random value as one token `\\0<shape>\\0<value>`."""
    out = []
    position = 0
    for found in SHAPE.finditer(text):
        out.extend(TOKEN.findall(text[position:found.start()]))
        plain = re.fullmatch(r"[0-9a-f]+", found.group()) or not scrambled(found.group())
        if found.lastgroup == "subject":
            # in pieces too short to be taken for a random value
            out.extend(re.findall(".{8}", found.group()))
        elif found.lastgroup in ("base64", "random") and plain:
            # hexadecimal digits, a path or a name are long, too: compared part by part
            out.extend(TOKEN.findall(found.group()))
        else:
            out.append("\0" + found.lastgroup + "\0" + found.group())
        position = found.end()
    out.extend(TOKEN.findall(text[position:]))
    return out


def plain(token):
    """The text of a token; a NUL of the text itself is a token of its own."""
    return token.split("\0", 2)[2] if len(token) > 1 and token[0] == "\0" else token


class Comparison:
    """What differs between a SQLite recording and that of another system."""

    def __init__(self, shift, clock=0):
        # seconds the other recording was made after this one
        self.shift = shift
        # the time of the other recording, and the seconds between the two at the place of
        # the comparison: the requests of two recordings do not take equally long
        self.clock = clock
        self.local_shift = shift
        # random values of the other recording and the values this one has in their place
        self.random = {}
        # hashes of files with other contents there: the hash of these contents in the replay
        self.files = {}
        # the clocks of the requests of the scenario at the place of the comparison: the time
        # in the other recording and in this one; and those of every scenario
        self.clocks = {}
        self.scenarios = {}
        # written dates and times of the other recording, and how this one writes them
        self.moments = {}
        # times both recordings have at the same place: the other one's and this one's
        self.times = {}
        # the request at the place of the comparison: its time in the other recording, and
        # the seconds between the recordings when it had ended
        self.local_time = 0
        self.local_end_shift = shift
        self.noise = collections.Counter()
        self.differences = []
        # tables whose rows the other system returned in another order
        self.row_orders = []

    def noise_class(self, a, b, moments):
        """The shape two differing tokens share when they are a random value or a time;
        `moments` are the date or time each of them is a part of."""
        if a[:1] == "\0" and b[:1] == "\0":
            shape = a.split("\0")[1]
            if shape != b.split("\0")[1]:
                return None
            values = a.split("\0", 2)[2], b.split("\0", 2)[2]
            if HEX.match(values[0]) and HEX.match(values[1]) and len(values[0]) == len(values[1]):
                return "hex"
            if shape in ("base64", "random") and not (scrambled(values[0]) and scrambled(values[1])):
                # a path or a name is long, too
                return None
            return shape
        if HEX.match(a) and HEX.match(b) and len(a) == len(b):
            return "hex"
        if DIGITS.match(a) and DIGITS.match(b):
            if len(a) >= 10 and len(b) >= 10 and self.same_time(int(a[:10]), int(b[:10])):
                self.times[int(b[:10])] = int(a[:10])
                return "timestamp"
            if len(a) <= 4 and len(b) <= 4 and self.same_moment(*moments):
                return "date"
            return None
        if (MIXED.match(a) and MIXED.match(b) and scrambled(a) and scrambled(b)) or (SECRET.match(a) and SECRET.match(b)):
            return "token"
        return None

    def written(self, text):
        """A date with hour and minute of the other recording as this recording writes it:
        the date of a time both have, where all such times agree. Else as it is."""
        form = "%Y-%m-%d %H:%M"
        here = {
            time.strftime(form, time.gmtime(base))
            for other, base in self.times.items()
            if time.strftime(form, time.gmtime(other)) == text
        }
        return here.pop() if len(here) == 1 else text

    def same_time(self, a, b):
        """Whether two times are the same moment of the two recordings: as far from the
        clock of one request in both, give or take the second that may pass within one.
        Where no request names its clock, as far apart as the recordings."""
        if not self.clocks:
            return abs(b - a - self.shift) <= 900
        # a time may be counted from the clock of an earlier request: an end of a session,
        # a cached page
        return any(abs((b - clock) - (a - here)) <= 1 for clock, here in self.clocks.items())

    def moved(self, value):
        """A value only the other recording has, with its times as this recording would
        have them: the clock of the replay is that of the SQLite recording."""
        if isinstance(value, dict):
            return {key: self.moved(item) for key, item in value.items()}
        if isinstance(value, list):
            return [self.moved(item) for item in value]
        if isinstance(value, bool) or not self.clock:
            return value
        if isinstance(value, int):
            if abs(value - self.clock) >= 86400:
                return value
            # the clock of this request or of another one, as it is here; else a time counted
            # from the clock when this request had ended
            if value == self.local_time:
                return value - self.local_shift
            return self.clocks[value] if value in self.clocks else value - self.local_end_shift
        if isinstance(value, str):
            # a random value that this recording has, too, under its value here: the replay
            # numbers random values by their first appearance
            parts = [self.random.get(plain(token), token) for token in tokens(value)]
            value = "".join(plain(part) for part in parts)
            # a date this recording writes, too, as it writes it
            value = MOMENT.sub(lambda found: self.moments.get(found.group()) or self.written(found.group()), value)
            return re.sub(
                # not the time of a file behind "?", which is no time of the recording
                r"(?<![0-9?])1[0-9]{9}(?![0-9])",
                lambda found: str(self.moved(int(found.group()))),
                value,
            )
        return value

    def same_moment(self, a, b):
        """Whether two dates or times are the same moment of the two recordings."""
        if not a or not b or a[:2] != b[:2]:
            return False
        if not a[0]:
            return (b[2][0] - a[2][0] - self.shift + 1200) % 86400 <= 2400
        tolerance = 1200 if a[1] else 86400 + abs(self.shift)
        return any(abs(y - x - self.shift) <= tolerance for x in a[2] for y in b[2])

    def text(self, a, b):
        """The other text with the values that are noise replaced by those of this side, and
        whether anything else differs."""
        if a.count("\n") == b.count("\n") and "\n" in a:
            # line by line: most lines of two bodies are equal
            lines = []
            differs = False
            for x, y in zip(a.split("\n"), b.split("\n")):
                if x != y:
                    y, line_differs = self.text(x, y)
                    differs = differs or line_differs
                lines.append(y)
            return "\n".join(lines), differs
        ta, tb = tokens(a), tokens(b)
        if len(ta) == len(tb):
            operations = [("replace", 0, len(ta), 0, len(tb))]
        else:
            # token by token while both begin alike, the same from the end, the rest compared
            start = 0
            while start < min(len(ta), len(tb)) and comparable(ta[start], tb[start]):
                start += 1
            end = 0
            while end < min(len(ta), len(tb)) - start and comparable(ta[-1 - end], tb[-1 - end]):
                end += 1
            # frequent tokens are left out of the search in long lists, which takes minutes otherwise
            middle_a, middle_b = ta[start:len(ta) - end], tb[start:len(tb) - end]
            is_long = len(middle_a) > 5000
            middle = difflib.SequenceMatcher(None, middle_a, middle_b, autojunk=is_long).get_opcodes()
            operations = [("replace", 0, start, 0, start)] if start else []
            operations += [
                (operation, a1 + start, a2 + start, b1 + start, b2 + start)
                for operation, a1, a2, b1, b2 in middle
            ]
            if end:
                operations.append(("replace", len(ta) - end, len(ta), len(tb) - end, len(tb)))
        out = []
        differs = False
        for operation, a1, a2, b1, b2 in operations:
            if operation == "equal":
                out.extend(tb[b1:b2])
            elif operation == "replace" and a2 - a1 == b2 - b1 and (
                a2 - a1 == 1 or len(ta) == len(tb) or a1 == 0 or a2 == len(ta)
            ):
                for index in range(a2 - a1):
                    x, y = ta[a1 + index], tb[b1 + index]
                    if x == y:
                        out.append(y)
                        continue
                    moments = moment(ta, a1 + index), moment(tb, b1 + index)
                    shape = self.noise_class(x, y, moments)
                    if shape == "date":
                        self.moments[moments[1][3][0]] = moments[0][3][0]
                    if shape and shape not in ("timestamp", "date", "remaining"):
                        self.random[plain(y)] = plain(x)
                    if shape:
                        self.noise[shape] += 1
                        out.append(x)
                    else:
                        differs = True
                        before = tb[b1 + index - 1] if b1 + index else ""
                        bare = plain(y)
                        if moments[1]:
                            # a part of a written date: the part of the date as it is here
                            written, place = moments[1][3]
                            here = TOKEN.findall(self.moments.get(written) or self.written(written))
                            out.append(here[place] if place < len(here) else bare)
                        else:
                            out.append(bare if before == "?" else self.moved(bare))
            else:
                differs = True
                before = tb[b1 - 1] if b1 else ""
                text = "".join(plain(token) for token in tb[b1:b2])
                out.append(self.moved(before + text)[len(before):] if before == "?" else self.moved(text))
        text = "".join(plain(token) for token in out)
        return text, differs

    def file(self, a, b, path):
        """A recorded file whose contents are compared, as its encoded contents and its hash only say
        that something differs."""
        try:
            old, new = (base64.b64decode(entry["content"]).decode("utf-8") for entry in (a, b))
        except UnicodeDecodeError:
            old = new = ""
        text, differs = self.text(old, new)
        if not differs:
            return a
        content = text.encode("utf-8")
        sha1 = hashlib.sha1(content).hexdigest()
        self.files[b["sha1"]] = sha1
        self.differences.append((path, "text", old, text))
        encoded = base64.b64encode(content).decode()
        return dict(a, size=len(content), sha1=sha1, content=encoded)

    def value(self, a, b, path):
        """`b` with noise replaced by the values of `a`; records the differences."""
        if isinstance(a, bool) or isinstance(b, bool) or type(a) is not type(b):
            if a != b or type(a) is not type(b):
                self.differences.append((path, "type" if type(a) is not type(b) else "value", a, b))
            return b
        if isinstance(a, dict) and "content" in a and "content" in b and a.get("sha1") != b.get("sha1"):
            return self.file(a, b, path)
        if isinstance(a, dict):
            # the clock of a request: what the request writes has its time
            # times are compared with the clocks of their own scenario only: any two times
            # are as far apart as two requests somewhere in the recordings
            self.clocks = self.scenarios.setdefault(tuple(path[:2]), {})
            clocks = [step_clock(a), step_clock(b)]
            if None not in clocks:
                self.local_time = clocks[1][0]
                self.local_shift = clocks[1][0] - clocks[0][0]
                self.local_end_shift = clocks[1][1] - clocks[0][1]
                # not in place of the clock an earlier request had started with
                self.clocks.setdefault(clocks[1][1], clocks[0][1])
                self.clocks[clocks[1][0]] = clocks[0][0]
            # a key may hold a random value, as the name of a cookie does
            free = [key for key in a if key not in b]
            out = {}
            names = []
            for key, other in b.items():
                name = key
                if key not in a:
                    shape = SHAPE.sub(lambda found: found.lastgroup, key)
                    same = [free_key for free_key in free if SHAPE.sub(lambda found: found.lastgroup, free_key) == shape]
                    if shape != key and same:
                        name = same[0]
                        free.remove(name)
                        self.noise["key"] += 1
                    else:
                        self.differences.append((path + [key], "added", None, other))
                        out[key] = self.moved(other)
                        continue
                names.append(name)
                out[name] = self.value(a[name], other, path + [name])
            for key in free:
                self.differences.append((path + [key], "removed", a[key], None))
            if not free and names != [key for key in a if key in names]:
                if path[-1:] == ["database"]:
                    # the tables of a database have no order
                    return {key: out[key] for key in list(a) + [key for key in out if key not in a]}
                self.differences.append((path, "key order", list(a), names))
            return out
        if isinstance(a, list):
            if len(a) != len(b) and path[-1:] == ["Set-Cookie"]:
                # how many nonces of open forms a response withdraws depends on the seconds
                # between the requests of a recording
                kept = [cookie for cookie in b if "typo3nonce_" not in cookie]
                if len(kept) == sum("typo3nonce_" not in cookie for cookie in a):
                    self.noise["nonce cookies"] += 1
                    others = iter(kept)
                    return [
                        cookie if "typo3nonce_" in cookie else self.value(cookie, next(others), path + [index])
                        for index, cookie in enumerate(a)
                    ]
            if len(a) != len(b):
                self.differences.append((path, "length", a, b))
                return self.moved(b)
            tables = {"database", "before", "after"}.intersection(path)
            if tables and a != b and all(isinstance(row, dict) for row in a + b):
                # the rows of a table: other systems return them in another order
                order = sorted(range(len(b)), key=lambda index: row_key(b[index]))
                base = sorted(range(len(a)), key=lambda index: row_key(a[index]))
                rows = [None] * len(a)
                for from_index, to_index in zip(order, base):
                    rows[to_index] = b[from_index]
                if rows != b:
                    self.row_orders.append(path)
                b = rows
            return [self.value(x, y, path + [index]) for index, (x, y) in enumerate(zip(a, b))]
        if a == b:
            return b
        if isinstance(a, str) and b in self.files:
            self.differences.append((path, "value", a, self.files[b]))
            return self.files[b]
        if isinstance(a, str):
            text, differs = self.text(a, b)
            if differs:
                self.differences.append((path, "text", a, text))
            return text
        if path[-1:] == ["timeAfter"] and path[-2:-1] == ["globals"]:
            # the clock the replay is given, not something a request answers
            self.noise["timestamp"] += 1
            return a
        if path[2:3] == ["database"] and 1_000_000_000 < a < 10_000_000_000 and abs(b - a - self.shift) <= 900:
            # a time of the rows a scenario starts with was set before its first request:
            # a clock of its own
            self.clocks[int(b)] = int(a)
        if 1_000_000_000 < a < 10_000_000_000 and self.same_time(int(a), int(b)):
            self.noise["timestamp"] += 1
            self.times[int(b)] = int(a)
            return a
        if 1e15 < a < 3e15 and abs(b - a - self.shift * 1_000_000) <= 900_000_000:
            self.noise["microtime"] += 1
            return a
        self.differences.append((path, "value", a, b))
        return self.moved(b)


def step_clock(step):
    """The time of the request of a recorded step or scenario, where it names one, and the
    time when it had ended."""
    for holder in (step, step.get("globals"), (step.get("response") or {}).get("globals") if isinstance(step.get("response"), dict) else None):
        if isinstance(holder, dict) and isinstance(holder.get("execTime"), int):
            end = holder.get("timeAfter")
            return holder["execTime"], end if isinstance(end, int) else holder["execTime"]
    return None


def row_key(row):
    """Orders the rows of a table alike on both sides: by uid, else by their values without
    long numbers, which may be times."""
    if isinstance(row.get("uid"), int):
        return (0, row["uid"], "")
    return (1, 0, re.sub(r"[0-9]{9,}|[0-9a-f]{32,}", "", json.dumps(row, sort_keys=True)))


def load(path):
    """A recording and the first time it names."""
    with open(path, encoding="utf-8") as file:
        text = file.read()
    found = re.search(r'"execTime": ?(1[0-9]{9})\b', text) or re.search(r'"(?:time|tstamp)": ?(1[0-9]{9})\b', text)
    return json.loads(text), int(found.group(1)) if found else 0


def general(path):
    parts = ["#" if isinstance(part, int) else str(part) for part in path]
    if len(parts) > 1 and parts[0] == "scenarios":
        parts[1] = "*"
    return "/" + "/".join(parts)


def excerpt(a, b):
    if not isinstance(a, str) or not isinstance(b, str):
        return "%s -> %s" % (json.dumps(a)[:150], json.dumps(b)[:150])
    start = 0
    while start < min(len(a), len(b)) and a[start] == b[start]:
        start += 1
    return "%r -> %r" % (a[max(0, start - 70):start + 130], b[max(0, start - 70):start + 130])


def is_recorded(path):
    directory = os.path.dirname(path)
    while not os.path.exists(os.path.join(directory, ".copied")) and len(directory) > len(RECORDINGS):
        directory = os.path.dirname(directory)
    marker = os.path.join(directory, ".copied")
    return os.path.exists(path) and os.path.exists(marker) and os.path.getmtime(path) > os.path.getmtime(marker)


def recorded(fixtures):
    """The fixtures with a recording of another system below var/recordings."""
    found = set()
    for server in SERVERS:
        for directory, _, files in os.walk(os.path.join(RECORDINGS, server)):
            for name in files:
                relative = os.path.relpath(os.path.join(directory, name), os.path.join(RECORDINGS, server))
                if name.endswith(".json") and is_recorded(os.path.join(directory, name)):
                    if not fixtures or relative in fixtures:
                        found.add(relative)
    return sorted(found)


def sqlite(relative):
    """The SQLite recording of the run: the one kept below var/recordings (-k), else the fixture."""
    kept = os.path.join(RECORDINGS, "sqlite", relative)
    return kept if is_recorded(kept) else os.path.join(ROOT, relative)


def compare(relative, server):
    """The comparison of a fixture on one server, or None where it was not recorded."""
    path = os.path.join(RECORDINGS, server, relative)
    if not is_recorded(path):
        return None
    base, base_clock = load(sqlite(relative))
    other, other_clock = load(path)
    comparison = Comparison(other_clock - base_clock, other_clock)
    comparison.schema = None
    environment = other.get("environment") if isinstance(other, dict) else None
    if isinstance(environment, dict) and isinstance(environment.get("schema"), dict):
        comparison.schema = environment["schema"]
        environment["schema"] = base["environment"]["schema"]
    comparison.base = base
    # twice: the first time finds the random values the two recordings share
    comparison.value(base, other, [])
    comparison.noise, comparison.differences, comparison.row_orders = collections.Counter(), [], []
    comparison.local_shift = comparison.shift
    comparison.result = comparison.value(base, other, [])
    return comparison


def report(fixtures):
    for relative in recorded(fixtures):
        print("== %s (%d bytes)" % (relative, os.path.getsize(sqlite(relative))))
        for server in SERVERS:
            comparison = compare(relative, server)
            if comparison is None:
                print("  %s: not recorded" % server)
                continue
            noise = ", ".join("%s %d" % item for item in sorted(comparison.noise.items()))
            stored = []
            changes(comparison.base, comparison.result, [], stored)
            size = len(json.dumps(stored, ensure_ascii=False, separators=(",", ":")).encode())
            print("  %s: %d differences, %d bytes to store; set aside: %s" % (
                server, len(comparison.differences), size, noise or "nothing"))
            if comparison.row_orders:
                tables = collections.Counter(path[-1] for path in comparison.row_orders)
                print("    rows in another order: %s" % ", ".join("%s %d" % item for item in sorted(tables.items())))
            groups = collections.OrderedDict()
            for path, kind, a, b in comparison.differences:
                groups.setdefault((general(path), kind), []).append((path, a, b))
            for (where, kind), cases in groups.items():
                path, a, b = cases[0]
                print("    %5d  %s  [%s]" % (len(cases), where, kind))
                print("           %s: %s" % ("/" + "/".join(map(str, path)), excerpt(a, b)))


def text_edits(a, b):
    """What turns the text `a` into `b`, line by line where both have the same lines."""
    if a.count("\n") == b.count("\n") and "\n" in a:
        edits = []
        offset = 0
        for x, y in zip(a.split("\n"), b.split("\n")):
            if x != y:
                edits[:0] = [[offset + at, removed, text] for at, removed, text in text_edits(x, y)]
            offset += len(x) + 1
        return edits
    ta, tb = TOKEN.findall(a), TOKEN.findall(b)
    # what both begin and end with is no work for the comparison
    start = 0
    while start < min(len(ta), len(tb)) and ta[start] == tb[start]:
        start += 1
    end = 0
    while end < min(len(ta), len(tb)) - start and ta[-1 - end] == tb[-1 - end]:
        end += 1
    offsets = [0]
    for token in ta:
        offsets.append(offsets[-1] + len(token))
    middle_a, middle_b = ta[start:len(ta) - end], tb[start:len(tb) - end]
    matcher = difflib.SequenceMatcher(None, middle_a, middle_b, autojunk=len(middle_a) > 20000)
    return [
        [offsets[start + a1], offsets[start + a2] - offsets[start + a1], "".join(middle_b[b1:b2])]
        for operation, a1, a2, b1, b2 in matcher.get_opcodes() if operation != "equal"
    ][::-1]


def changes(a, b, path, out):
    """What turns `a` into `b`: a list of {"at": path, "value" | "edits" | "remove"}."""
    if isinstance(a, dict) and isinstance(b, dict) and list(b) == [key for key in a if key in b]:
        for key in a:
            if key not in b:
                out.append({"at": path + [key], "remove": True})
            else:
                changes(a[key], b[key], path + [key], out)
        return
    if isinstance(a, list) and isinstance(b, list) and len(a) == len(b):
        for index, (x, y) in enumerate(zip(a, b)):
            changes(x, y, path + [index], out)
        return
    if type(a) is type(b) and a == b and not isinstance(a, (dict, list)):
        return
    if isinstance(a, str) and isinstance(b, str) and len(b) > 200:
        # [offset in characters, characters removed, text inserted], from the end
        edits = text_edits(a, b)
        if len(json.dumps(edits)) < len(b):
            out.append({"at": path, "edits": edits})
            return
    out.append({"at": path, "value": b})


def store(fixtures):
    schemas = os.path.join(ROOT, "crates", "schema", "tests", "fixtures", "systems")
    for relative in recorded(fixtures):
        with open(sqlite(relative), "rb") as kept, open(os.path.join(ROOT, relative), "rb") as fixture:
            if kept.read() != fixture.read():
                print("%s: skipped, the fixture is not the SQLite recording of this run" % relative)
                continue
        servers = collections.OrderedDict()
        groups = collections.OrderedDict()
        for server in SERVERS:
            comparison = compare(relative, server)
            if comparison is None:
                continue
            out = []
            changes(comparison.base, comparison.result, [], out)
            servers[server] = None
            if comparison.schema:
                statements = json.dumps(comparison.schema["statements"], ensure_ascii=False)
                servers[server] = hashlib.sha1(statements.encode()).hexdigest()[:16]
                os.makedirs(os.path.join(schemas, server), exist_ok=True)
                with open(os.path.join(schemas, server, servers[server] + ".json"), "w", encoding="utf-8") as file:
                    file.write(json.dumps(comparison.schema, ensure_ascii=False, indent=1) + "\n")
            # a change that several servers share is stored once
            for change in out:
                groups.setdefault(json.dumps(change, ensure_ascii=False), (change, []))[1].append(server)
        if not servers:
            continue
        entries = collections.OrderedDict()
        for change, sharing in groups.values():
            entries.setdefault(tuple(sharing), []).append(change)
        target = os.path.join(ROOT, relative[:-len(".json")] + ".systems.json")
        compact = {"ensure_ascii": False, "separators": (",", ":")}
        with open(target, "w", encoding="utf-8") as file:
            file.write('{"servers":%s,\n"differences":[\n' % json.dumps(servers, **compact))
            file.write(",\n".join(
                json.dumps({"servers": list(sharing), "changes": found}, **compact) for sharing, found in entries.items()
            ))
            file.write("\n]}\n")
        print("%s: %d bytes; %s" % (
            os.path.relpath(target, ROOT), os.path.getsize(target),
            "; ".join("%s: %d changes" % (",".join(sharing), len(found)) for sharing, found in entries.items()),
        ))

def schemas(directories):
    """For fixtures that are replayed on the servers as SQLite recorded them (DataHandler):
    writes <directory>/systems.json, which names for every SQLite schema of the fixtures the
    file with the statements of each server. A schema is a file below shared/, named by a
    run as environment.schema."""
    for directory in directories or ["crates/datahandler/tests/fixtures"]:
        index = collections.OrderedDict()
        for server in SERVERS:
            recorded_directory = os.path.join(RECORDINGS, server, directory)
            for name in sorted(os.listdir(recorded_directory) if os.path.isdir(recorded_directory) else []):
                path = os.path.join(recorded_directory, name)
                if not name.endswith(".json") or not is_recorded(path) or not os.path.exists(os.path.join(ROOT, directory, name)):
                    continue
                with open(os.path.join(ROOT, directory, name), encoding="utf-8") as file:
                    tests = {test["name"]: test for test in json.load(file)["tests"]}
                with open(path, encoding="utf-8") as file:
                    recorded_tests = json.load(file)["tests"]
                for test in recorded_tests:
                    runs = tests.get(test["name"], {}).get("runs") or []
                    for run, recorded_run in zip(runs, test.get("runs") or []):
                        known = index.setdefault(run["environment"]["schema"], collections.OrderedDict())
                        if server in known:
                            continue
                        shared = os.path.join(recorded_directory, "shared", recorded_run["environment"]["schema"] + ".json")
                        with open(shared, encoding="utf-8") as file:
                            schema = json.load(file)["schema"]
                        statements = json.dumps(schema["statements"], ensure_ascii=False)
                        known[server] = hashlib.sha1(statements.encode()).hexdigest()[:16]
                        target = os.path.join(ROOT, "crates", "schema", "tests", "fixtures", "systems", server)
                        os.makedirs(target, exist_ok=True)
                        with open(os.path.join(target, known[server] + ".json"), "w", encoding="utf-8") as file:
                            file.write(json.dumps(schema, ensure_ascii=False, indent=1) + "\n")
        with open(os.path.join(ROOT, directory, "systems.json"), "w", encoding="utf-8") as file:
            file.write(json.dumps(index, indent=1) + "\n")
        print("%s/systems.json: %d schemas" % (directory, len(index)))


if __name__ == "__main__":
    commands = {"report": report, "store": store, "schemas": schemas}
    if len(sys.argv) < 2 or sys.argv[1] not in commands:
        sys.exit(__doc__)
    commands[sys.argv[1]](sys.argv[2:])
