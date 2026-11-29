import unittest
from unittest.mock import Mock, patch

from recognize import recognize_formula


class FormulaRetryTests(unittest.TestCase):
    def read(self, source_text, *readings):
        engine = Mock(side_effect=[(reading, 0) for reading in readings])
        page = Mock()
        page.get_textbox.return_value = source_text
        with patch("recognize.render", return_value=[[0]]):
            return recognize_formula(engine, page, None, 3)

    def test_selects_corroborated_argument_even_with_missing_pdf_glyph(self):
        baseline = r"g(t,\,\varsigma)=\Gamma(t)"
        revised = r"g(t,\,z)=\Gamma(t)"
        self.assertEqual(self.read("g(t,z)�(t)", baseline, revised, revised), revised)

    def test_does_not_use_text_counts_to_override_conflicting_structure(self):
        baseline = r"g(t,\xi)=a^2"
        self.assertEqual(self.read("g(t,z)=a2", baseline, "g(t,z)=a^2", "g(t,z)=a_2"), baseline)

    def test_preserves_first_reading_for_scans_and_matching_letters(self):
        for source in ("", "f(x,y)=2"):
            self.assertEqual(self.read(source, "f(x,y)=2"), "f(x,y)=2")


if __name__ == "__main__":
    unittest.main()
