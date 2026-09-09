"""
Text Processing Utilities

Reusable text manipulation functions for:
- Truncation with ellipsis
- Sentence scoring and extraction
- Text cleaning and normalization
"""

import re

from app.config.settings import settings


def calculate_sentence_score(position: int, length: int, total_sentences: int) -> float:
    """
    Calculate relevance score for a sentence based on position and length.
    Earlier sentences and longer sentences score higher.

    """
    # Earlier = more important
    position_weight = 1.0 / (position + 1)

    # Longer = more informative (capped at 1.0)
    length_weight = min(length / settings.TEXT_SENTENCE_WEIGHT_DENOMINATOR, 1.0)

    # Weighted combination
    score = (
        position_weight * settings.SENTENCE_SCORE_POSITION_WEIGHT
        + length_weight * settings.SENTENCE_SCORE_LENGTH_WEIGHT
    )

    return score


def split_into_sentences(text: str, min_length: int = None) -> list[str]:
    """
    Split text into sentences with optional minimum length filter.

    """
    if min_length is None:
        min_length = settings.TEXT_MIN_SENTENCE_LENGTH

    if not text:
        return []

    # Split by sentence-ending punctuation
    sentences = re.split(r'[.!?]+', text)

    # Filter and clean
    sentences = [s.strip() for s in sentences if s.strip() and len(s.strip()) >= min_length]

    return sentences

