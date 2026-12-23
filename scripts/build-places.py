#!/usr/bin/env python3
"""Make crates/blaze-app-core/assets/places.bin, the places Blaze knows by name (task #263), with their
time zones (task #270).

    python3 scripts/build-places.py FOLDER

FOLDER holds three files from https://download.geonames.org/export/dump/ (CC BY 4.0):
cities500.zip, admin1CodesASCII.txt and countryInfo.txt. The format is read by
crates/blaze-app-core/src/places.rs. Numbers are little endian, and all of it is one zlib stream:

    u32 places, u32 regions, u32 countries, u32 zones
    places x u16 latitude   -90..90 degrees as 0..65535, ascending
    places x u16 longitude  -180..180 degrees as 0..65535
    places x u8  size       round(7 ln population), and 128 more for a part of a town
    places x u16 region
    places x u16 zone
    regions x u8 country
    names, each ending in a line feed: places, regions, countries, zones such as Europe/Rome
"""
import math
import re
import struct
import sys
import zipfile
import zlib
from pathlib import Path

folder = Path(sys.argv[1])
out = Path(__file__).parent.parent / "crates/blaze-app-core/assets/places.bin"


def lines(name):
    text = (folder / name).read_text(encoding="utf-8")
    return [line.split("\t") for line in text.splitlines() if line and line[0] != "#"]


countries = {row[0]: row[4] for row in lines("countryInfo.txt")}
country_at = {code: i for i, code in enumerate(countries)}
region_names = {row[0]: row[1] for row in lines("admin1CodesASCII.txt")}

with zipfile.ZipFile(folder / "cities500.zip") as z:
    rows = [line.split("\t") for line in z.read("cities500.txt").decode().splitlines()]

places, regions, zones = [], {}, {}
for row in rows:
    name, lat, lon, kind = row[1], float(row[4]), float(row[5]), row[7]
    country, region, people = row[8], f"{row[8]}.{row[10]}", int(row[14] or 0)
    if kind in ("PPLH", "PPLQ", "PPLW", "PPLCH") or country not in countries:
        continue  # places that aren't there any more
    part = kind == "PPLX"
    # "Paris 16 Passy" is a part of Paris called Passy. The bare numbers say little to anyone.
    if m := re.match(r"(Paris|Lyon|Marseille) \d+\S*( .*)?$", name):
        name, part = (m[2] or "").strip(), True
        if not name or name == "Arrondissement":
            continue
    size = min(127, round(7 * math.log(people))) if people > 0 else 0
    at = regions.setdefault((region, country), len(regions))
    y, x = round((lat + 90) / 180 * 65535), round((lon + 180) / 360 * 65535) % 65536
    # By name, and never as an offset: Alberta and British Columbia gave up changing their clocks in 2026.
    zone = zones.setdefault(row[17], len(zones))
    places.append((y, x, size | (128 if part else 0), at, zone, name))
places.sort()

names = [p[5] for p in places] + [region_names.get(r, "") for r, _ in regions]
names += list(countries.values()) + list(zones)
assert all(zones), "every place has a time zone"
assert not any("\n" in n for n in names) and len(regions) < 65536 and len(countries) < 256
n = len(places)
raw = b"".join([
    struct.pack("<IIII", n, len(regions), len(countries), len(zones)),
    struct.pack(f"<{n}H", *(p[0] for p in places)),
    struct.pack(f"<{n}H", *(p[1] for p in places)),
    bytes(p[2] for p in places),
    struct.pack(f"<{n}H", *(p[3] for p in places)),
    struct.pack(f"<{n}H", *(p[4] for p in places)),
    bytes(country_at[c] for _, c in regions),
    "".join(name + "\n" for name in names).encode(),
])
out.write_bytes(zlib.compress(raw, 9))
print(f"{n} places, {len(regions)} regions, {len(zones)} zones, {len(raw) / 1e6:.1f} MB, {out.stat().st_size / 1e6:.1f} MB compressed")
