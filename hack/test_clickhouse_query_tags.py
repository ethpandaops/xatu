import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from clickhouse_query_tags import field_tags, stabilize, stabilize_directory, violations


BASE = "message Query {\n  string context_id = 1;\n  string mode = 2;\n}\n"


class QueryTags(unittest.TestCase):
    def test_unchanged_tags_and_new_fields_pass(self):
        self.assertEqual(violations(BASE, BASE), [])
        self.assertEqual(violations(BASE, BASE.replace("}\n", "  string extra = 3;\n}\n")), [])

    def test_swapped_tags_are_rejected_independently_of_regeneration(self):
        swapped = BASE.replace("context_id = 1", "context_id = 2").replace("mode = 2", "mode = 1")
        self.assertTrue(violations(BASE, swapped))
        self.assertEqual(stabilize(BASE, swapped), BASE)

    def test_removed_fields_and_messages_are_rejected(self):
        self.assertTrue(violations(BASE, BASE.replace("  string mode = 2;\n", "")))
        self.assertTrue(violations(BASE, ""))

    def test_regeneration_preserves_maps_and_oneofs_and_allocates_colliding_fields(self):
        old = (
            "message Query {\n"
            "  map<string, uint64> labels = 1;\n"
            "  oneof range {\n    uint64 start = 2;\n  }\n}\n"
        )
        generated = old.replace("labels = 1", "labels = 3").replace(
            "message Query {\n", "message Query {\n  uint64 length = 1;\n"
        )
        self.assertTrue(violations(old, generated))
        stable = stabilize(old, generated)
        self.assertEqual(field_tags(stable), {"Query": {"labels": 1, "start": 2, "length": 3}})
        self.assertEqual(violations(old, stable), [])
        self.assertEqual(stabilize(old, stable), stable)

    def test_new_tags_skip_the_reserved_range(self):
        base = "message Query {\n  string original = 18999;\n}\n"
        generated = base.replace("}\n", "  string extra = 18999;\n}\n")
        self.assertEqual(field_tags(stabilize(base, generated))["Query"]["extra"], 20000)

    def test_new_columns_keep_low_tags_with_pagination_fields_present(self):
        base = BASE.replace("}\n", "  string pagination = 300003;\n}\n")
        generated = base.replace("}\n", "  string extra = 2;\n}\n")
        self.assertEqual(field_tags(stabilize(base, generated))["Query"]["extra"], 3)

    def test_matching_files_are_stabilized_without_a_telemetry_column(self):
        with TemporaryDirectory() as directory:
            previous, generated = (Path(directory) / name for name in ("previous", "generated"))
            previous.mkdir()
            generated.mkdir()
            (previous / "beacon_block.proto").write_text(BASE)
            output = generated / "beacon_block.proto"
            output.write_text(BASE.replace("mode = 2", "mode = 10"))
            fresh = generated / "new_table.proto"
            fresh.write_text(BASE)
            stabilize_directory(previous, generated)
            self.assertEqual(output.read_text(), BASE)
            self.assertEqual(fresh.read_text(), BASE)


if __name__ == "__main__":
    unittest.main()
