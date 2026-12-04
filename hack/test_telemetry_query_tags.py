import importlib.util
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location(
    "query_tags", Path(__file__).with_name("check-telemetry-query-tags.py")
)
checker = importlib.util.module_from_spec(spec)
spec.loader.exec_module(checker)
BASE = "message Query {\n  string context_id = 1;\n  string mode = 2;\n}\n"


class QueryTags(unittest.TestCase):
    def test_unchanged_tags_and_new_fields(self):
        self.assertEqual(checker.violations(BASE, BASE), [])
        self.assertEqual(checker.violations(BASE, BASE.replace("}\n", "  string extra = 3;\n}\n")), [])

    def test_swapped_tags_are_rejected_independently_of_regeneration(self):
        swapped = BASE.replace("context_id = 1", "context_id = 2").replace("mode = 2", "mode = 1")
        self.assertTrue(checker.violations(BASE, swapped))

    def test_reusing_a_published_tag_is_rejected(self):
        self.assertTrue(checker.violations(BASE, BASE.replace("}\n", "  string extra = 1;\n}\n")))

    def test_removed_fields_and_messages_are_rejected(self):
        self.assertTrue(checker.violations(BASE, BASE.replace("  string mode = 2;\n", "")))
        self.assertTrue(checker.violations(BASE, ""))


if __name__ == "__main__":
    unittest.main()
