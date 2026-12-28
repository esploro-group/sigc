"""CrewAI-compatible guardrails for validating sigc signal output."""

import re
from typing import Any, Callable, Optional, Tuple

from . import _native as pysigc

_SIG_BLOCK = re.compile(
    r"```[ \t]*sig[ \t]*\r?\n(?P<source>.*?)```",
    re.IGNORECASE | re.DOTALL,
)
_NO_SIGNAL_MESSAGE = (
    "No signal found. Please provide one fenced sig block containing the "
    "complete signal source."
)
_REPAIR_GUIDANCE = (
    "Please rewrite the signal without using future data and retry."
)


def _extract_signal(raw: Any) -> Optional[str]:
    if not isinstance(raw, str):
        return None

    match = _SIG_BLOCK.search(raw)
    source = match.group("source") if match else raw
    source = source.replace("\r\n", "\n").strip()
    # Some statements require a terminal newline in the compiler.
    return f"{source}\n" if source else None


def _compiler_failure(error: RuntimeError) -> str:
    diagnostic = str(error)
    if "look-ahead" in diagnostic.lower():
        return f"{diagnostic}\nLook-ahead bias detected. {_REPAIR_GUIDANCE}"
    return f"{diagnostic}\n{_REPAIR_GUIDANCE}"


def sigc_guardrail(*, backtest: bool = False) -> Callable[[Any], Tuple[bool, Any]]:
    """Return a CrewAI-compatible guardrail for agent-produced sigc output."""

    def guardrail(output: Any) -> Tuple[bool, Any]:
        source = _extract_signal(getattr(output, "raw", None))
        if source is None:
            return False, _NO_SIGNAL_MESSAGE

        try:
            pysigc.compile(source)
        except RuntimeError as error:
            return False, _compiler_failure(error)

        if not backtest:
            return True, source

        try:
            result = pysigc.backtest(source)
        except RuntimeError as error:
            return (
                False,
                (
                    f"Backtest failed: {error}\n"
                    "Please correct the signal so it can be backtested and retry."
                ),
            )

        return True, {"source": source, "metrics": result.to_dict()}

    return guardrail
