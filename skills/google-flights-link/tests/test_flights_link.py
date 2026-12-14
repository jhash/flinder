import contextlib
import importlib.util
import io
import json
import pathlib
import unittest

SKILL = pathlib.Path(__file__).resolve().parent.parent
SPEC = importlib.util.spec_from_file_location("flights_link", SKILL / "scripts" / "flights_link.py")
flights_link = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(flights_link)
GOLDEN = json.loads((SKILL / "tests" / "golden.json").read_text(encoding="utf-8"))


def run_cli(*argv):
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        code = flights_link.main(list(argv))
    return code, out.getvalue().strip(), err.getvalue()


def golden(name):
    return next(case for case in GOLDEN if case["name"] == name)


class GoldenParity(unittest.TestCase):
    def test_golden_has_cases(self):
        self.assertGreaterEqual(len(GOLDEN), 10)

    def test_every_golden_url_is_byte_identical(self):
        for case in GOLDEN:
            with self.subTest(case["name"]):
                self.assertEqual(flights_link.build_url(case["input"]), case["url"])

    def test_cli_flags_match_golden_round_trip(self):
        code, url, _ = run_cli(
            "--from", "JFK", "--to", "LAX", "--depart", "2027-01-08", "--return", "2027-01-13",
            "--depart-window", "08:00-12:00", "--arrive-window", "-21:30",
            "--return-depart-window", "17:00-", "--return-arrive-window", "06:15-23:59",
        )
        self.assertEqual(code, 0)
        self.assertEqual(url, golden("round_trip_time_windows")["url"])

    def test_cli_legs_match_golden_multi_city(self):
        code, url, _ = run_cli(
            "--leg", "JFK", "LAX", "2027-01-08", "08:00-12:00",
            "--leg", "LAX", "HNL", "2027-01-12", "", "-20:00",
            "--leg", "HNL", "JFK", "2027-01-18",
            "--max-stops", "1",
        )
        self.assertEqual(code, 0)
        self.assertEqual(url, golden("multi_city_windows_one_stop")["url"])

    def test_lowercase_codes_and_city_name_normalise(self):
        spec = dict(golden("nyc_city_wide_round_trip")["input"], **{"from": "nyc", "to": "lax"})
        self.assertEqual(flights_link.build_url(spec), golden("nyc_city_wide_round_trip")["url"])

    def test_hl_only_changes_the_language_param(self):
        spec = dict(golden("one_way")["input"], hl="de")
        self.assertEqual(flights_link.build_url(spec), golden("one_way")["url"].replace("hl=en", "hl=de"))


class Rejections(unittest.TestCase):
    def test_bad_inputs_exit_with_an_error(self):
        bad = [
            ["--from", "JFK", "--to", "LAX", "--depart", "2027-02-30"],
            ["--from", "JFK", "--to", "LAX", "--depart", "2027-01-08", "--depart-window", "20:00-08:00"],
            ["--from", "JFK", "--to", "LAX", "--depart", "2027-01-08", "--arrive-window", "9am"],
            ["--from", "JFK", "--depart", "2027-01-08"],
            ["--from", "JFK", "--to", "LAX", "--depart", "2027-01-08", "--adults", "0"],
            ["--leg", "JFK", "LAX"],
        ]
        for argv in bad:
            with self.subTest(argv):
                code, url, err = run_cli(*argv)
                self.assertEqual(code, 2)
                self.assertEqual(url, "")
                self.assertTrue(err.startswith("error: "))


if __name__ == "__main__":
    unittest.main()
