#!/usr/bin/env python3
# Rebuilds crates/core/data/airports.tsv and countries.tsv from OurAirports (public domain); pass local CSVs or it downloads them.

import csv
import io
import sys
import urllib.request
from pathlib import Path

BASE = "https://davidmegginson.github.io/ourairports-data/"
OUT = Path(__file__).resolve().parent.parent / "crates" / "core" / "data"
SIZES = {"large_airport": "L", "medium_airport": "M"}


def read(arg, name):
    if arg:
        return Path(arg).read_text(encoding="utf-8")
    with urllib.request.urlopen(BASE + name) as response:
        return response.read().decode("utf-8")


def clean(text):
    return " ".join(text.replace("\t", " ").split())


def latin_keywords(text):
    words = (clean(word) for word in text.split(","))
    return ", ".join(w for w in words if w and all(ord(c) < 0x250 for c in w))


def main(args):
    airports_csv = read(args[0] if args else None, "airports.csv")
    countries_csv = read(args[1] if len(args) > 1 else None, "countries.csv")
    rows = {}
    for row in csv.DictReader(io.StringIO(airports_csv)):
        code = row["iata_code"].strip().upper()
        if row["scheduled_service"] != "yes" or len(code) != 3 or not code.isalnum():
            continue
        name = clean(row["name"])
        city = clean(row["municipality"]) or name
        size = SIZES.get(row["type"], "S")
        keywords = latin_keywords(row["keywords"])
        rows[code] = (code, name, city, row["iso_country"], size, keywords)
    used = {row[3] for row in rows.values()}
    countries = sorted(
        (row["code"], clean(row["name"]))
        for row in csv.DictReader(io.StringIO(countries_csv))
        if row["code"] in used
    )
    OUT.mkdir(parents=True, exist_ok=True)
    with open(OUT / "airports.tsv", "w", encoding="utf-8", newline="\n") as out:
        for code in sorted(rows):
            out.write("\t".join(rows[code]) + "\n")
    with open(OUT / "countries.tsv", "w", encoding="utf-8", newline="\n") as out:
        for code, name in countries:
            out.write(f"{code}\t{name}\n")
    print(f"{len(rows)} airports, {len(countries)} countries -> {OUT}")


if __name__ == "__main__":
    main(sys.argv[1:])
