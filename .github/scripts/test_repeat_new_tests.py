import io
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import patch

import repeat_new_tests as new

SOURCE = """\
fn helper() {
    work();
}

mod tests {
    #[test]
    fn first() {
        if x {
            y();
        }
    }

    #[tokio::test(start_paused = true)]
    #[ignore]
    async fn second() {
        z();
    }

    #[gpui::test]
    fn third(cx: &mut TestAppContext) {}
}
"""


class FindTests(unittest.TestCase):
    def test_a_changed_line_belongs_to_the_test_around_it(self):
        for lines, names in (({2}, set()), ({9}, {"first"}), ({6}, {"first"}), ({11}, {"first"}), ({1, 3}, set()),
                             ({14}, {"second"}), ({16}, {"second"}), ({7, 16}, {"first", "second"})):
            with self.subTest(lines=lines):
                self.assertEqual(new.tests_at(SOURCE, lines), names)

    def test_a_brace_in_a_string_or_an_empty_test_hides_no_test(self):
        source = '#[test]\nfn a() {\n    let s = r#"\n}\n"#;\n    go(s);\n}\n#[test]\nfn b() {}\n#[test]\nfn c() {\n}\n'
        self.assertEqual(new.tests_at(source, {6}), {"a"})
        self.assertEqual(new.tests_at(source, {9}), {"b"})
        self.assertEqual(new.tests_at(source, {12}), {"c"})

    def test_a_namesake_in_another_module_is_left_alone(self):
        package = Path("/r/crates/x")
        self.assertEqual(new.module_of(package / "src/a/b.rs", package), "a::b::")
        self.assertEqual(new.module_of(package / "src/a/mod.rs", package), "a::")
        self.assertEqual(new.module_of(package / "src/lib.rs", package), "")
        self.assertEqual(new.module_of(package / "tests/run.rs", package), "")
        tests = ["a::tests::same", "b::tests::same", "b::tests::other"]
        self.assertEqual(new.pick(tests, [["a::", "same"]]), ["a::tests::same"])
        self.assertEqual(new.pick(tests, [["elsewhere::", "other"]]), ["b::tests::other"])

    def test_reads_the_new_side_of_a_diff(self):
        diff = ("--- a/a.rs\n+++ b/a.rs\n@@ -1 +1,2 @@ fn a\n+x\n+y\n@@ -9,2 +10,0 @@\n-z\n-z\n"
                "--- a/gone.rs\n+++ /dev/null\n@@ -1,3 +0,0 @@\n-x\n")
        self.assertEqual(new.changed_lines(diff), {"a.rs": {1, 2, 10}})


class RepeatTests(unittest.TestCase):
    def repeat(self, code):
        out = io.StringIO()
        with redirect_stdout(out):
            result = new.repeat([sys.executable, "-c", code], "x")
        return result, out.getvalue()

    def test_a_test_that_fails_on_a_later_run_fails_the_step(self):
        with tempfile.TemporaryDirectory() as folder:
            count = Path(folder, "count")
            count.write_text("")
            code = f"import sys; f=open({str(count)!r},'a'); f.write('x'); f.close(); sys.exit(len(open({str(count)!r}).read()) == 3)"
            result, out = self.repeat(code)
        self.assertEqual(result, 1)
        self.assertIn("run 3 of 20", out)

    def test_a_hung_test_fails_the_step(self):
        with patch.object(new, "HUNG", 0.5):
            result, out = self.repeat("import time; time.sleep(5)")
        self.assertEqual(result, 1)
        self.assertIn("hung on run 1", out)

    def test_a_steady_test_runs_every_time_and_a_slow_one_stops_early(self):
        self.assertEqual(self.repeat("")[0], 0)
        with patch.object(new, "SECONDS", 0):
            result, out = self.repeat("")
        self.assertEqual(result, 0)
        self.assertIn("passed 1 times", out)


if __name__ == "__main__":
    unittest.main()
