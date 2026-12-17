"""Check the competitor-watch verdict on synthetic benchmark results."""

from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parent / "competitor_watch.py"
HEADER = "operation\tsubject\tside\tnanos\tpeak_bytes\n"


class CompetitorWatchTests(unittest.TestCase):
    def judge(self, rows: str, *flags: str) -> int:
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            results = directory / "run.tsv"
            results.write_text(HEADER + rows)
            return subprocess.run(
                [sys.executable, str(SCRIPT), str(results), "--report",
                 str(directory / "report.md"), *flags],
                capture_output=True, check=False,
            ).returncode

    def test_we_win_when_faster_and_smaller(self):
        rows = "read\tours\tours\t100\t100\nread\tthem\tcompetitor\t200\t50\n"
        self.assertEqual(self.judge(rows), 0)

    def test_competitor_better_on_both_is_a_loss(self):
        rows = "read\tours\tours\t100\t100\nread\tthem\tcompetitor\t50\t50\n"
        self.assertEqual(self.judge(rows), 1)

    def test_speed_metric_counts_a_faster_competitor(self):
        rows = "read\tours\tours\t100\t100\nread\tthem\tcompetitor\t50\t500\n"
        self.assertEqual(self.judge(rows, "--metric", "speed"), 1)

    def test_no_competitor_rows_is_an_error(self):
        self.assertEqual(self.judge("read\tours\tours\t100\t100\n"), 2)


if __name__ == "__main__":
    unittest.main()
