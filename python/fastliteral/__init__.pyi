import ast
from typing import Any

__version__: str
__all__: list[str]

def literal_eval(node_or_string: str | ast.AST, /) -> Any: ...
