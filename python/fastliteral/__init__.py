"""Fast, drop-in replacement for Python's ``ast.literal_eval``."""

from fastliteral._fastliteral import literal_eval

__version__ = "0.1.0"
__all__ = ["__version__", "literal_eval"]
