"""
Entity Validation Service

Handles entity extraction and validation against context sources.
Uses spaCy NLP when available, falls back to pattern-based extraction.

"""

import logging
import re

# NLP for entity extraction (optional - graceful fallback)
try:
    import spacy

    nlp = spacy.load('en_core_web_sm')
    SPACY_AVAILABLE = True
except (ImportError, OSError):
    SPACY_AVAILABLE = False
    nlp = None

from app.config.settings import settings

logger = logging.getLogger(__name__)

# Log NLP availability
if SPACY_AVAILABLE:
    logger.info('spaCy NLP loaded successfully for intelligent entity extraction')
else:
    logger.warning(
        'spaCy not available. Using pattern-based entity extraction. '
        'Install with: pip install spacy && python -m spacy download en_core_web_sm'
    )


# Words that are capitalised in ordinary prose without naming anything. Kept as
# explicit sets rather than suffix patterns: suffix guessing cannot tell a
# nationality from a country, so `-an` discarded Iran, Japan, Sudan and Taiwan,
# and a substring test for 'net'/'line'/'hub' discarded Netflix, Caroline and
# Hubble. An entity wrongly discarded here is never validated at all, which is
# the failure mode that quietly disarms the factual guard.
_NATIONALITIES = {
    'american', 'british', 'english', 'french', 'german', 'italian', 'spanish',
    'portuguese', 'dutch', 'belgian', 'swiss', 'austrian', 'polish', 'czech',
    'russian', 'ukrainian', 'greek', 'turkish', 'chinese', 'japanese', 'korean',
    'indian', 'pakistani', 'vietnamese', 'thai', 'malaysian', 'indonesian',
    'filipino', 'australian', 'canadian', 'mexican', 'brazilian', 'argentinian',
    'african', 'european', 'asian', 'nordic', 'scandinavian', 'arab', 'arabic',
    'israeli', 'egyptian', 'nigerian', 'kenyan', 'ethiopian', 'moroccan',
    'irish', 'scottish', 'welsh', 'danish', 'swedish', 'norwegian', 'finnish',
    'western', 'eastern', 'northern', 'southern',
}
_DAYS = {'monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday'}
_MONTHS = {
    'january', 'february', 'march', 'april', 'may', 'june', 'july',
    'august', 'september', 'october', 'november', 'december',
}
# Generic product/platform nouns that carry no factual claim on their own.
_GENERIC_TECH = {
    'internet', 'web', 'website', 'websites', 'email', 'e-mail', 'online',
    'app', 'apps', 'software', 'hardware', 'server', 'servers', 'database',
    'browser', 'computer', 'phone', 'mobile', 'desktop', 'cloud',
}
_SENTENCE_STARTERS = {
    'the', 'this', 'that', 'these', 'those', 'a', 'an', 'i', 'it', 'they',
    'we', 'you', 'he', 'she', 'there', 'here', 'and', 'but', 'or', 'so',
    'if', 'when', 'while', 'however', 'also', 'yes', 'no', 'ok', 'okay',
}


def is_common_word(word: str) -> bool:
    """
    Whether a capitalised token is ordinary prose rather than a named thing.

    Membership tests only. Any word not on a list is treated as a real entity,
    so the cost of an omission is one extra entity to verify, while the cost of
    a wrong match is an entity that is never checked at all.
    """
    word_lower = word.lower().strip()

    if len(word_lower) <= 1:
        return True

    return (
        word_lower in _NATIONALITIES
        or word_lower in _DAYS
        or word_lower in _MONTHS
        or word_lower in _GENERIC_TECH
        or word_lower in _SENTENCE_STARTERS
    )


def extract_entities_pattern_based(text: str) -> list[str]:
    """
    Pattern-based entity extraction (fallback when spaCy unavailable).

    """
    if not text:
        return []

    # Extract all capitalized phrases
    raw_entities = re.findall(r'\b[A-Z][a-z]+(?:\s[A-Z][a-z]+)*\b', text)

    filtered = []
    seen = set()

    for entity in raw_entities:
        # Skip common words
        if is_common_word(entity):
            continue

        # Skip very short single words (likely not entities)
        if len(entity) < 3 and ' ' not in entity:
            continue

        # De-duplicate
        entity_lower = entity.lower()
        if entity_lower in seen:
            continue

        seen.add(entity_lower)
        filtered.append(entity)

    return filtered


def extract_entities_nlp(text: str) -> list[str]:
    """
    NLP-powered entity extraction using spaCy.
    More accurate, reduces false positives.

    """
    if not text or not nlp:
        return []

    try:
        doc = nlp(text)

        # Only flag specific entity types that could be hallucinations:
        relevant_labels = {
            'PERSON',
            'ORG',
            'GPE',
            'PRODUCT',
            'EVENT',
            'WORK_OF_ART',
            'LAW',
            'NORP',
            'FAC',
        }

        entities = []
        seen = set()

        for ent in doc.ents:
            if ent.label_ not in relevant_labels:
                continue

            entity_text = ent.text.strip()

            # Skip common words even if tagged as entities
            if is_common_word(entity_text):
                continue

            # Deduplicate
            entity_lower = entity_text.lower()
            if entity_lower in seen:
                continue

            seen.add(entity_lower)
            entities.append(entity_text)

        logger.debug('NLP entity extraction: %s entities from %s chars', len(entities), len(text))

        return entities

    except Exception as e:
        logger.warning('spaCy entity extraction failed: %s. Using pattern fallback.', e)
        return extract_entities_pattern_based(text)


def extract_entities(text: str) -> list[str]:
    """
    Extract named entities with intelligent filtering.
    Uses spaCy NLP if available, falls back to pattern-based extraction.

    """
    if not text:
        return []

    # Use NLP if available, otherwise fall back to pattern matching
    if SPACY_AVAILABLE and nlp:
        entities = extract_entities_nlp(text)
        logger.debug('Entity extraction: NLP mode (spaCy) - %s entities', len(entities))
    else:
        entities = extract_entities_pattern_based(text)
        logger.debug('Entity extraction: Pattern mode (fallback) - %s entities', len(entities))

    return entities


def _singular(word: str) -> str:
    """Best-effort singular form, for matching across an inflection."""
    for suffix, replacement in (('ies', 'y'), ('es', ''), ('s', '')):
        if word.endswith(suffix) and len(word) - len(suffix) >= 3:
            return word[: -len(suffix)] + replacement
    return word


def _word_in(needle: str, haystack_lower: str) -> bool:
    """
    Word-boundary match, tolerant of plurals in either direction.

    Inflection has to be handled on both sides: the answer may say "Reports"
    where the source says "report", or the reverse. Only whole words count —
    unanchored matching is what made this verify "Microsoft" against
    "microphone".
    """
    if not needle:
        return False
    forms = {needle, _singular(needle)}
    # company -> companies, city -> cities: the y/ies pair needs its own form
    # because it is not a plain suffix addition.
    if needle.endswith('y') and len(needle) > 3:
        forms.add(needle[:-1] + 'ies')
    for form in forms:
        if not form:
            continue
        stem = re.escape(form)
        if re.search(rf"\b{stem}(?:s|es|'s)?\b", haystack_lower):
            return True
    return False


def is_entity_in_context(entity: str, context: str) -> bool:
    """
    Whether an entity from the answer is supported by the context.

    Every test is anchored at word boundaries. Naked substring matching was the
    reason this returned True far too often: a 5-character prefix verified
    "Microsoft" against the word "microphone" and "Brandon" against "brand",
    and a multi-word entity was accepted when any single word of it appeared,
    so "Microsoft Azure" was verified by an unrelated mention of "azure".
    A guard that verifies almost everything is the same as no guard.
    """
    entity_lower = entity.lower().strip()
    context_lower = context.lower()
    if not entity_lower:
        return False

    # The whole entity, as words.
    if _word_in(entity_lower, context_lower):
        return True

    parts = [p for p in entity_lower.split() if len(p) > 3]
    if len(parts) > 1:
        # Every significant word has to be present. "Steven Fauci" is not
        # supported by a source that only mentions some other Steven.
        if all(_word_in(p, context_lower) for p in parts):
            return True

    # An acronym in the context standing in for the spelled-out name.
    if len(entity_lower.split()) > 1:
        words = entity_lower.split()
        acronym = ''.join(w[0] for w in words if len(w) > 2)
        if len(acronym) >= 2 and _word_in(acronym, context_lower):
            return True

    return False


def validate_entities(answer: str, factual_blocks: list[str] | None = None) -> list[str]:
    """
    Return entities from the answer that are not found in the FACTUAL context.

    Only file, memory and web blocks count as factual. History and follow-up
    context are deliberately excluded: they carry confidence 0.0 and an entity
    appearing there is not evidence of anything.

    With no factual context the answer is not making a sourced claim, so there
    is nothing to verify and the result is empty. Reporting every entity as
    unverified here would put an ordinary greeting at the highest factual risk
    and cap its confidence, which is the guard crying wolf on the one case it
    has no opinion about.
    """
    entities = extract_entities(answer)
    if not entities:
        return []

    if not factual_blocks:
        logger.debug('No factual context: entity validation not applicable')
        return []

    context_text = '\n\n'.join(factual_blocks)
    if not context_text:
        return []

    unverified = []
    for entity in entities:
        if not is_entity_in_context(entity, context_text):
            unverified.append(entity)

    logger.debug(
        'Entity validation result: %s total → %s unverified (verified: %s)',
        len(entities),
        len(unverified),
        len(entities) - len(unverified),
        extra={'source': 'entity_validation'},
    )

    return unverified


def assess_factual_guard(unverified: list[str]) -> dict:
    """
    Determine risk level and confidence cap based on unverified entities.
    """
    count = len(unverified)

    if count >= settings.FACTUAL_GUARD_HIGH_UNVERIFIED:
        return {'risk': 'HIGH', 'cap': settings.FACTUAL_GUARD_HIGH_CAP}

    if count >= settings.FACTUAL_GUARD_MED_UNVERIFIED:
        return {'risk': 'MED', 'cap': settings.FACTUAL_GUARD_MED_CAP}

    if count > 0:
        return {'risk': 'LOW', 'cap': settings.FACTUAL_GUARD_LOW_CAP}

    return {'risk': 'NONE', 'cap': 1.0}


def detect_uncertainty(
    source_used: str,
    confidence: float,
    response_text: str,
) -> list[dict]:
    """
    Identify things the assistant might be unsure about.

    """
    flags = []

    # Flag 1: Low confidence in selected source
    if confidence < settings.CONFIDENCE_UNCERTAINTY:
        flags.append(
            {
                'aspect': f'Selected source ({source_used}) has low confidence',
                'confidence': confidence,
                'suggested_actions': ['search_web', 'ask_user'],
            }
        )

    # Flag 2: Uncertainty language in response
    uncertainty_patterns = [
        r'\bmight\b',
        r'\bcould\b',
        r'\bpossibly\b',
        r'\bunclear\b',
        r'\bassume\b',
        r'I\'m not sure',
        r'uncertain',
        r'confusing',
    ]

    if any(re.search(p, response_text, re.IGNORECASE) for p in uncertainty_patterns):
        flags.append(
            {
                'aspect': 'Response contains uncertainty language',
                'confidence': 0.6,
                'suggested_actions': ['search_web', 'ask_user'],
            }
        )

    return flags
