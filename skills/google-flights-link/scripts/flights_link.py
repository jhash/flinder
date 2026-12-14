#!/usr/bin/env python3
"""Build a Google Flights search link offline, encoded exactly like Flinder."""

import argparse
import base64
import datetime
import json
import sys

ADULT, CHILD, INFANT_ON_LAP, INFANT_IN_SEAT = 1, 2, 3, 4
ROUND_TRIP, ONE_WAY, MULTI_CITY = 1, 2, 3
CITY_KIND = 2
FIRST_HOUR, LAST_HOUR = 0, 23
CABINS = {"economy": 1, "premium_economy": 2, "business": 3, "first": 4}
CITIES = {"NYC": "/m/02_286"}
RESULTS_URL = "https://www.google.com/travel/flights?tfs={tfs}&tfu=EgQIABABIgA&hl={hl}&curr={currency}"


class LinkError(ValueError):
    pass


def varint(n):
    n &= (1 << 64) - 1
    out = bytearray()
    while n >= 0x80:
        out.append((n & 0x7F) | 0x80)
        n >>= 7
    out.append(n)
    return bytes(out)


def key(tag, wire_type):
    return varint(tag << 3 | wire_type)


def int_field(tag, value):
    return b"" if value is None else key(tag, 0) + varint(value)


def bytes_field(tag, data):
    return key(tag, 2) + varint(len(data)) + data


def string_field(tag, text):
    return bytes_field(tag, text.encode()) if text else b""


def place(code):
    code = code.strip()
    if not code:
        raise LinkError("airport codes must not be empty")
    if code.startswith("/"):
        return code
    code = code.upper()
    return CITIES.get(code, code)


def airport(code):
    kind = CITY_KIND if code.startswith("/") else None
    return int_field(1, kind) + string_field(2, code)


def parse_clock(text):
    text = text.strip()
    if not text:
        return None
    try:
        return datetime.datetime.strptime(text, "%H:%M").time()
    except ValueError:
        raise LinkError(f"times must be HH:MM, got {text!r}") from None


def parse_window(text):
    text = (text or "").strip()
    if not text:
        return None, None
    if "-" not in text:
        raise LinkError(f"expected a window like 12:00-, -18:00 or 08:00-20:00, got {text!r}")
    after, before = (parse_clock(side) for side in text.split("-", 1))
    if after is not None and before is not None and after >= before:
        raise LinkError(f"a window must end after it starts; overnight windows like {text} are not supported")
    return after, before


def earliest_hour(after):
    return FIRST_HOUR if after is None else after.hour


def latest_hour(before):
    if before is None:
        return LAST_HOUR
    return max(before.hour + (before.minute > 0) - 1, FIRST_HOUR)


def hours(depart_window, arrive_window):
    depart, arrive = parse_window(depart_window), parse_window(arrive_window)
    if depart == (None, None) and arrive == (None, None):
        return [None] * 4
    return [earliest_hour(depart[0]), latest_hour(depart[1]), earliest_hour(arrive[0]), latest_hour(arrive[1])]


def parse_date(text):
    try:
        return datetime.date.fromisoformat(str(text).strip()).isoformat()
    except ValueError:
        raise LinkError(f"invalid date {text!r}, expected YYYY-MM-DD") from None


def flight_data(leg, max_stops):
    window_hours = hours(leg.get("depart_window"), leg.get("arrive_window"))
    return (
        string_field(2, parse_date(leg["date"]))
        + int_field(5, max_stops)
        + b"".join(int_field(tag, hour) for tag, hour in zip((8, 9, 10, 11), window_hours))
        + bytes_field(13, airport(place(leg["from"])))
        + bytes_field(14, airport(place(leg["to"])))
    )


def count(spec, name, default=0):
    value = spec.get(name, default)
    if not isinstance(value, int) or value < 0 or value > 9:
        raise LinkError(f"{name} must be a whole number from 0 to 9")
    return value


def passenger_codes(spec):
    adults = count(spec, "adults", 1)
    if adults < 1:
        raise LinkError("at least one adult is required")
    groups = [
        (ADULT, adults),
        (CHILD, count(spec, "children")),
        (INFANT_IN_SEAT, count(spec, "infants_in_seat")),
        (INFANT_ON_LAP, count(spec, "infants_on_lap")),
    ]
    return [code for code, n in groups for _ in range(n)]


def cabin_code(spec):
    cabin = str(spec.get("cabin", "economy")).lower().replace("-", "_").replace(" ", "_")
    if cabin not in CABINS:
        raise LinkError(f"cabin must be one of {', '.join(CABINS)}")
    return CABINS[cabin]


def max_stops(spec):
    stops = spec.get("max_stops")
    if stops is not None and (not isinstance(stops, int) or stops < 0 or stops > 255):
        raise LinkError("max_stops must be a whole number, 0 for nonstop")
    return stops


def legs_and_trip(spec):
    if spec.get("legs"):
        if any(spec.get(k) for k in ("from", "to", "depart", "return")):
            raise LinkError("give either legs (multi-city) or from/to/depart, not both")
        return list(spec["legs"]), MULTI_CITY
    for name in ("from", "to", "depart"):
        if not spec.get(name):
            raise LinkError(f"missing {name}")
    outbound = {
        "from": spec["from"],
        "to": spec["to"],
        "date": spec["depart"],
        "depart_window": spec.get("depart_window"),
        "arrive_window": spec.get("arrive_window"),
    }
    if not spec.get("return"):
        return [outbound], ONE_WAY
    back = {
        "from": spec["to"],
        "to": spec["from"],
        "date": spec["return"],
        "depart_window": spec.get("return_depart_window"),
        "arrive_window": spec.get("return_arrive_window"),
    }
    return [outbound, back], ROUND_TRIP


def encode_tfs(spec):
    legs, trip = legs_and_trip(spec)
    for leg in legs:
        for name in ("from", "to", "date"):
            if not leg.get(name):
                raise LinkError(f"every leg needs {name}")
    stops = max_stops(spec)
    info = (
        b"".join(bytes_field(3, flight_data(leg, stops)) for leg in legs)
        + b"".join(int_field(8, code) for code in passenger_codes(spec))
        + int_field(9, cabin_code(spec))
        + int_field(19, trip)
    )
    return base64.urlsafe_b64encode(info).rstrip(b"=").decode()


def build_url(spec):
    currency = str(spec.get("currency") or "USD").upper()
    hl = str(spec.get("hl") or "en")
    return RESULTS_URL.format(tfs=encode_tfs(spec), hl=hl, currency=currency)


def leg_from_args(values):
    if not 3 <= len(values) <= 5:
        raise LinkError("--leg takes FROM TO DATE [DEPART_WINDOW [ARRIVE_WINDOW]]")
    names = ("from", "to", "date", "depart_window", "arrive_window")
    return dict(zip(names, values))


def spec_from_args(args):
    spec = {
        "from": args.origin,
        "to": args.destination,
        "depart": args.depart,
        "return": args.return_date,
        "depart_window": args.depart_window,
        "arrive_window": args.arrive_window,
        "return_depart_window": args.return_depart_window,
        "return_arrive_window": args.return_arrive_window,
        "legs": [leg_from_args(values) for values in args.leg or []],
        "adults": args.adults,
        "children": args.children,
        "infants_in_seat": args.infants_in_seat,
        "infants_on_lap": args.infants_on_lap,
        "cabin": args.cabin,
        "max_stops": args.max_stops,
        "currency": args.currency,
        "hl": args.hl,
    }
    return {name: value for name, value in spec.items() if value not in (None, [])}


def read_json(source):
    text = sys.stdin.read() if source == "-" else open(source, encoding="utf-8").read()
    spec = json.loads(text)
    if not isinstance(spec, dict):
        raise LinkError("JSON input must be an object")
    return spec


def parser():
    p = argparse.ArgumentParser(
        description="Print a Google Flights search link. Offline: nothing is fetched.",
        epilog="Airports are IATA codes; NYC or a Knowledge Graph id like /m/02_286 searches a whole city. "
        "Windows are HH:MM-HH:MM with either side optional, e.g. 08:00-12:00, 17:00-, -21:00.",
    )
    p.add_argument("--json", metavar="FILE", help="read the whole search as a JSON object from FILE, or - for stdin")
    p.add_argument("--from", dest="origin", metavar="CODE", help="origin airport or city")
    p.add_argument("--to", dest="destination", metavar="CODE", help="destination airport or city")
    p.add_argument("--depart", metavar="YYYY-MM-DD", help="outbound date")
    p.add_argument("--return", dest="return_date", metavar="YYYY-MM-DD", help="return date; omit for one way")
    p.add_argument("--depart-window", metavar="HH:MM-HH:MM", help="outbound departure time window")
    p.add_argument("--arrive-window", metavar="HH:MM-HH:MM", help="outbound arrival time window")
    p.add_argument("--return-depart-window", metavar="HH:MM-HH:MM", help="return departure time window")
    p.add_argument("--return-arrive-window", metavar="HH:MM-HH:MM", help="return arrival time window")
    p.add_argument(
        "--leg",
        nargs="+",
        action="append",
        metavar="ARG",
        help="multi-city leg: FROM TO DATE [DEPART_WINDOW [ARRIVE_WINDOW]]; repeat once per leg, in order",
    )
    p.add_argument("--adults", type=int, help="adults (default 1)")
    p.add_argument("--children", type=int, help="children aged 2-11")
    p.add_argument("--infants-in-seat", type=int, help="infants with their own seat")
    p.add_argument("--infants-on-lap", type=int, help="infants on a lap")
    p.add_argument("--cabin", choices=list(CABINS), help="cabin (default economy)")
    p.add_argument("--max-stops", type=int, help="most stops per leg, 0 for nonstop (default any)")
    p.add_argument("--currency", help="ISO currency code (default USD)")
    p.add_argument("--hl", help="Google interface language (default en)")
    return p


def main(argv=None):
    args = parser().parse_args(argv)
    try:
        spec = read_json(args.json) if args.json else spec_from_args(args)
        print(build_url(spec))
    except (LinkError, KeyError, json.JSONDecodeError, OSError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
