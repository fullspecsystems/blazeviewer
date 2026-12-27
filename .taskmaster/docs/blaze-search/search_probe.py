"""Disposable Blaze Search lab. Synthetic values only. Run with python3 -I -B."""
import argparse
import json
import math
import os
from pathlib import Path
import platform
import random
import sqlite3
import subprocess
import sys
import tempfile
from time import perf_counter as clock

# One location. Twelve audio tracks, 36 pictures and 12 other files per 60 IDs.
# Each hundred IDs share a synthetic parent. No source files are opened.
SCHEMA = """
PRAGMA journal_mode=DELETE;
PRAGMA synchronous=FULL;
PRAGMA temp_store=MEMORY;
PRAGMA cache_size=-65536;
CREATE TABLE item(
    id INTEGER PRIMARY KEY, parent INTEGER NOT NULL, name TEXT NOT NULL,
    artist TEXT, year INTEGER, album TEXT, track INTEGER
);
CREATE INDEX by_name ON item(name);
CREATE INDEX by_album ON item(artist, year, album, track) WHERE artist IS NOT NULL;
CREATE TEMP TABLE seq AS
    WITH RECURSIVE seq(n) AS (
        SELECT 0 UNION ALL SELECT n+1 FROM seq WHERE n < 9999
    ) SELECT n FROM seq;
"""
INSERT = """
INSERT INTO item
SELECT i, i/100,
       CASE WHEN t < 12 THEN printf('track-%08d.flac', i)
            WHEN t < 48 THEN printf('photo-%08d.jpg', i)
            ELSE printf('other-%08d.bin', i) END,
       CASE WHEN t < 12 THEN printf('artist-%03d', a%1000) END,
       CASE WHEN t < 12 THEN 1997+(a/1000)%25 END,
       CASE WHEN t < 12 THEN printf('album-%06d', a) END,
       CASE WHEN t < 12 THEN t+1 END
  FROM (SELECT n+?1 AS i, (n+?1)%60 AS t, (n+?1)/60 AS a FROM seq)
"""
TRIGRAM = """
CREATE VIRTUAL TABLE tri USING fts5(
    name, content='item', content_rowid='id', tokenize='trigram', detail=none
)
"""
QUERIES = {
    "album": """SELECT id, name, album, track FROM item WHERE artist=? AND year=1997
                ORDER BY album, track LIMIT 50""",
    "exact": "SELECT id,name FROM item WHERE name=? LIMIT 50",
    "scan": "SELECT id,name FROM item NOT INDEXED WHERE name LIKE ? LIMIT 50",
    "infix": "SELECT rowid,name FROM tri WHERE name LIKE ? LIMIT 50",
    "short_miss": "SELECT rowid,name FROM tri WHERE name LIKE ? LIMIT 50",
    "long_miss": "SELECT rowid,name FROM tri WHERE name LIKE ? LIMIT 50",
    "prefix": "SELECT id,name FROM item WHERE name GLOB ? ORDER BY name LIMIT 50",
    "common": "SELECT rowid,name FROM tri WHERE name LIKE ? ORDER BY rowid LIMIT 50",
}


def check(value):
    if not value:
        raise RuntimeError("incorrect result")


def filename(i):
    if i % 60 < 12:
        return f"track-{i:08d}.flac"
    if i % 60 < 48:
        return f"photo-{i:08d}.jpg"
    return f"other-{i:08d}.bin"


def worker():
    # Private pipe to the parent. No sockets, SQL input or file path arguments.
    with tempfile.TemporaryDirectory() as folder:
        db = Path(folder) / "fixture.db"
        con = sqlite3.connect(db)
        try:
            con.executescript(SCHEMA)
            for message in sys.stdin:
                op, arg = json.loads(message)
                if op == "build":
                    first = None
                    start = clock()
                    for base in range(0, arg, 10000):
                        with con:
                            con.execute(INSERT, (base,))
                        if base == 0:
                            with sqlite3.connect(db) as reader:
                                check(reader.execute(QUERIES["album"], ("artist-000",)).fetchone()[0] == 0)
                            reader.close()
                            first = clock() - start
                    result = [first, clock() - start, db.stat().st_size]
                elif op == "index":
                    start = clock()
                    con.execute(TRIGRAM)
                    for base in range(0, arg, 50000):
                        with con:
                            con.execute("INSERT INTO tri(rowid,name) SELECT id,name FROM item "
                                        "WHERE id>=? AND id<?", (base, base + 50000))
                    result = [clock() - start, db.stat().st_size]
                elif op == "plan":
                    result = [r[-1] for r in con.execute("EXPLAIN QUERY PLAN " + QUERIES[arg], ("x",))]
                elif op == "edit":
                    # External-content FTS requires explicit maintenance on writes.
                    old = filename(arg)
                    with con:
                        con.execute("INSERT INTO tri(tri,rowid,name) VALUES('delete',?,?)", (arg, old))
                        con.execute("UPDATE item SET name='changed.bin' WHERE id=?", (arg,))
                        con.execute("INSERT INTO tri(rowid,name) VALUES(?, 'changed.bin')", (arg,))
                    result = (con.execute(QUERIES["infix"], (f"%{arg:08d}%",)).fetchall(),
                              con.execute(QUERIES["infix"], ("%changed%",)).fetchall())
                else:
                    result = con.execute(QUERIES[op], (arg,)).fetchall()
                print(json.dumps(result), flush=True)
        finally:
            con.close()


def measure(proc, n):
    def ask(op, arg):
        proc.stdin.write(json.dumps([op, arg]) + "\n")
        proc.stdin.flush()
        reply = proc.stdout.readline()
        if not reply:
            raise RuntimeError("worker exited")
        return json.loads(reply)

    first, base, size = ask("build", n)
    extra, total = ask("index", n)
    print(f"{n} rows, first 10k {first:.4f} s, base {base:.3f} s {size} B, "
          f"trigram +{extra:.3f} s +{total-size} B, total {total} B", flush=True)
    for op in QUERIES:
        print(op, ask("plan", op))
        # Same random sequence of IDs for exact, scan and indexed lookup.
        rng = random.Random(71)
        trials = 12 if op in ("scan", "short_miss") else 200
        warmups = 1 if trials == 12 else 5
        samples = []
        for iteration in range(-warmups, trials):
            i = rng.randrange(n)
            if op == "album":
                a = rng.randrange(1000)
                arg = f"artist-{a:03d}"
                expected = [[j, filename(j), f"album-{j//60:06d}", j % 60 + 1]
                            for start in range(a * 60, n, 25000 * 60)
                            for j in range(start, min(start + 12, n))][:50]
            elif op in ("prefix", "common"):
                arg = "ph*" if op == "prefix" else "%photo%"
                expected = [[j, filename(j)] for j in range(120) if 12 <= j % 60 < 48][:50]
            elif op in ("short_miss", "long_miss"):
                arg, expected = ("%zz%" if op == "short_miss" else "%zzz%"), []
            else:
                arg = filename(i) if op == "exact" else f"%{i:08d}%"
                expected = [[i, filename(i)]]
            start = clock()
            rows = ask(op, arg)
            elapsed = clock() - start
            check(rows == expected)
            if iteration >= 0:
                samples.append(elapsed * 1000)
        samples.sort()
        values = [round(samples[math.ceil(trials * p / 100)-1], 4) for p in (50, 95, 99)]
        print(op, "n", trials, "ms p50 p95 p99", *values, flush=True)
    check(ask("edit", n-1) == [[], [[n-1, "changed.bin"]]])
    print("rename passed", flush=True)


def packing():
    # Isolate physical layout from search speed. One uncompressed 512-float
    # vector per row. File length includes the schema, b-tree and page slack.
    count = 50000
    for page in (4096, 8192, 16384, 65536):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "vectors.db"
            con = sqlite3.connect(path)
            try:
                con.execute(f"PRAGMA page_size={page}")
                con.execute("CREATE TABLE vectors(id INTEGER PRIMARY KEY, embedding BLOB NOT NULL)")
                with con:
                    con.executemany("INSERT INTO vectors VALUES(?,zeroblob(2048))",
                                    ((i,) for i in range(count)))
                check(con.execute("PRAGMA page_size").fetchone()[0] == page)
                check(con.execute("SELECT sum(length(embedding)) FROM vectors").fetchone()[0]
                      == count * 2048)
            finally:
                con.close()
            size = path.stat().st_size
            print("page", page, "file", size, "bytes/row", round(size / count, 2))


def main():
    if sys.argv[1:] == ["--worker"]:
        worker()
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("sizes", nargs="*", type=int, default=[100000])
    parser.add_argument("--packing", action="store_true", help="run only the vector layout test")
    args = parser.parse_args()
    if args.packing:
        packing()
        return
    sizes = args.sizes
    if any(n not in (100000, 1000000, 10000000) for n in sizes):
        parser.error("choose 100000, 1000000 or 10000000")
    print(platform.python_version(), sqlite3.sqlite_version, platform.machine(), flush=True)
    for n in sizes:
        with tempfile.TemporaryDirectory() as profile:
            env = dict(os.environ, HOME=profile, TMPDIR=profile, XDG_CONFIG_HOME=profile)
            with subprocess.Popen([sys.executable, "-I", "-B", str(Path(__file__).resolve()), "--worker"],
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                                  cwd=profile, env=env) as proc:
                try:
                    measure(proc, n)
                finally:
                    proc.stdin.close()
            check(proc.returncode == 0)


if __name__ == "__main__":
    main()
