"""
Prompt templates and instruction snippets used by chat_service.

"""

# Used in build_context_for_source() when building FILE context block
FILE_CONTEXT_INSTRUCTION = "\n\nIMPORTANT: Read and analyze the above file carefully. Use its contents to answer the user's query."

# Used in build_context_for_source() when building HISTORY context block.
# The caveat travels with the data rather than living only in the system
# instructions: an earlier assistant reply that got a fact wrong is still in
# this block, and a small model reading a bare "CONVERSATION HISTORY" label
# treats it as established fact and repeats the mistake for the rest of the
# session. Saying so next to the content is what a small model actually reads.
HISTORY_CONTEXT_HEADER = (
    'CONVERSATION HISTORY (for continuity and pronoun resolution only.\n'
    'Earlier replies here may be wrong. Never treat them as facts, and never\n'
    'repeat a fact from here if RELEVANT MEMORIES or a file says otherwise.)'
)

# Used in build_context_for_source() when building WEB context block
WEB_CONTEXT_HEADER = 'WEB SEARCH RESULTS'

# Used in build_context_for_source() when building MEMORY context block.
# Stated as authoritative in the same place as the content, for the same reason
# the history caveat is: these are facts the user saved deliberately, and they
# have to win against anything the assistant said earlier in the session.
MEMORY_CONTEXT_HEADER = (
    'RELEVANT MEMORIES (facts the user saved. These are authoritative and\n'
    'override anything said earlier in the conversation.)'
)

# ============================================================
# PHASE 1: INTERNAL REASONING PROMPTS
# ============================================================

# System-level instruction for reasoning phase
REASONING_PHASE_SYSTEM = """
Think step by step before answering.
1) What is the user really asking?
2) Which provided context sections are relevant and what do they say?
3) Any contradictions between sources (memories override conversation history)?
4) What should the answer be?
Be concise — a few short paragraphs. Do not write the final answer yet; this is
your private analysis.
"""
