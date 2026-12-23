import unittest
from normalize import normalize, speakable

class NormalizationTests(unittest.TestCase):
    def test_decorative_rules_are_not_spoken(self):
        self.assertEqual(speakable('-'*72),'')
        self.assertEqual(speakable('Dick Francis ============'),'Dick Francis')
        self.assertEqual(speakable('Contents -------- CHAPTER ONE'),'Contents CHAPTER ONE')
        self.assertEqual(speakable('Wait... what?'),'Wait... what?')
    def test_currency(self):
        self.assertEqual(normalize('Pay $12.50, £1.01 or €20.'),'Pay twelve dollars and fifty cents, one pound and one penny or twenty euros.')
    def test_dates(self):
        self.assertEqual(normalize('Jan. 3, 2025 and 2025-12-22.'),'January third, twenty twenty five and December twenty second, twenty twenty five.')
    def test_abbreviations(self):
        self.assertEqual(normalize('Dr. Smith and Mr. J. R. Hart.'),'Doctor Smith and Mister J R Hart.')
    def test_numerals(self):
        self.assertEqual(normalize('Chapter IV. Part XII. 1,234 and 3.14, 25%.'),'Chapter four. Part twelve. one thousand two hundred thirty four and three point one four, twenty five percent.')
    def test_time(self):
        self.assertEqual(normalize('At 9:05 a.m. and 10:30.'),'At nine oh five A M and ten thirty.')
    def test_plain_text_preserved(self):
        text='The moon shone over the quiet garden. Nothing stirred.'
        self.assertEqual(normalize(text),text)
    def test_roman_word_is_not_a_number(self):
        self.assertEqual(normalize('I will mix the paint.'),'I will mix the paint.')
    def test_integer_punctuation(self):
        self.assertEqual(normalize('There were 3, then 4.'),'There were three, then four.')

if __name__=='__main__':unittest.main()
