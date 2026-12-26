"""Offline tests for the optional CrewAI-compatible signal guardrail."""

import pathlib
import pickle
from types import SimpleNamespace

import pysigc
import pytest
from pysigc import crewai as crewai_module
from pysigc.crewai import sigc_guardrail

REPO = pathlib.Path(__file__).resolve().parents[3]
QUICKSTART = (REPO / "examples" / "quickstart.sig").read_text(encoding="utf-8")
FUTURE_RETURN = (
    REPO / "examples" / "leaky" / "future_return.sig"
).read_text(encoding="utf-8")
LEAD_PEEK = (REPO / "examples" / "leaky" / "lead_peek.sig").read_text(
    encoding="utf-8"
)
SAFE_MOMENTUM = (
    REPO / "examples" / "leaky" / "safe_momentum.sig"
).read_text(encoding="utf-8")


@pytest.fixture(autouse=True)
def _repo_cwd(monkeypatch):
    monkeypatch.chdir(REPO)


def _output(raw):
    return SimpleNamespace(raw=raw)


@pytest.mark.parametrize(
    "raw",
    [
        f"```sig\n{QUICKSTART.strip()}\n```",
        f"```sig\n{QUICKSTART.strip()}```",
        f"{QUICKSTART.strip()}\n",
        QUICKSTART.strip(),
        QUICKSTART.replace("\n", "\r\n"),
        ("```sig\n" + QUICKSTART.rstrip("\n") + "\n```").replace("\n", "\r\n"),
    ],
    ids=[
        "fenced-with-terminal-newline",
        "fenced-without-terminal-newline",
        "unfenced-with-terminal-newline",
        "unfenced-without-terminal-newline",
        "unfenced-crlf",
        "fenced-crlf",
    ],
)
def test_successful_result_round_trips_to_compile(raw):
    passed, value = sigc_guardrail()(_output(raw))

    assert passed is True
    assert value.endswith("\n")
    assert pysigc.compile(value).nodes > 0


def test_valid_fenced_signal_returns_source():
    source = QUICKSTART.strip()

    passed, value = sigc_guardrail()(_output(f"Here is the signal:\n```sig\n{source}\n```"))

    assert passed is True
    assert value == f"{source}\n"


def test_valid_unfenced_signal_returns_source():
    source = QUICKSTART.strip()

    passed, value = sigc_guardrail()(_output(source))

    assert passed is True
    assert value == f"{source}\n"


def test_plain_object_with_raw_is_accepted():
    class TaskOutput:
        raw = QUICKSTART

    passed, value = sigc_guardrail()(TaskOutput())

    assert passed is True
    assert value == f"{QUICKSTART.strip()}\n"


def test_legacy_native_function_pickle_still_resolves():
    assert pickle.loads(b"cpysigc.pysigc\ncompile\n.") is pysigc.compile


@pytest.mark.parametrize(
    "source",
    [FUTURE_RETURN, LEAD_PEEK],
    ids=["future-return", "lead-peek"],
)
def test_lookahead_signals_are_rejected_with_repair_guidance(source):
    passed, message = sigc_guardrail()(_output(source))

    assert passed is False
    assert "look-ahead bias" in message
    assert "rewrite the signal without using future data" in message


def test_safe_momentum_is_accepted():
    passed, value = sigc_guardrail()(_output(SAFE_MOMENTUM))

    assert passed is True
    assert value == f"{SAFE_MOMENTUM.strip()}\n"


def test_compiler_diagnostic_is_preserved():
    with pytest.raises(RuntimeError) as exc_info:
        pysigc.compile(FUTURE_RETURN)

    passed, message = sigc_guardrail()(_output(FUTURE_RETURN))

    assert passed is False
    assert str(exc_info.value) in message


def test_compiler_diagnostic_matches_normalized_source():
    source = FUTURE_RETURN.rstrip("\r\n")
    with pytest.raises(RuntimeError) as exc_info:
        pysigc.compile(f"{source}\n")

    passed, message = sigc_guardrail()(_output(source))

    assert passed is False
    assert message.startswith(str(exc_info.value))


def test_malformed_signal_is_rejected():
    passed, message = sigc_guardrail()(_output("this is not valid sigc syntax"))

    assert passed is False
    assert "Parse error:" in message
    assert "rewrite the signal without using future data" in message


@pytest.mark.parametrize("raw", [None, 42, "", "  \r\n\t", "```sig\n \r\n```"])
def test_empty_signal_content_requests_a_fenced_signal(raw):
    passed, message = sigc_guardrail()(_output(raw))

    assert passed is False
    assert "one fenced sig block" in message


def test_missing_raw_requests_a_fenced_signal():
    passed, message = sigc_guardrail()(object())

    assert passed is False
    assert "one fenced sig block" in message


def test_first_matching_sig_block_wins():
    source = QUICKSTART.strip()
    raw = f"```sig\n{source}\n```\n```sig\n{FUTURE_RETURN}\n```"

    passed, value = sigc_guardrail()(_output(raw))

    assert passed is True
    assert value == f"{source}\n"


def test_successful_optional_backtest_returns_metrics():
    source = QUICKSTART.strip()

    passed, value = sigc_guardrail(backtest=True)(_output(source))

    assert passed is True
    assert value["source"] == f"{source}\n"
    assert set(value["metrics"]) == {
        "total_return",
        "annualized_return",
        "sharpe_ratio",
        "max_drawdown",
        "turnover",
    }


def test_optional_backtest_failure_is_returned_as_guardrail_failure(monkeypatch):
    def fail_backtest(source):
        raise RuntimeError("backtest data unavailable")

    monkeypatch.setattr(crewai_module.pysigc, "backtest", fail_backtest)

    passed, message = sigc_guardrail(backtest=True)(_output(QUICKSTART))

    assert passed is False
    assert "backtest data unavailable" in message


def test_import_and_execution_do_not_require_crewai():
    assert callable(sigc_guardrail())


def test_real_crewai_guardrail_retry_without_network(monkeypatch):
    monkeypatch.setenv("CREWAI_DISABLE_TELEMETRY", "true")
    monkeypatch.setenv("CREWAI_TRACING_ENABLED", "false")
    pytest.importorskip("crewai")
    from crewai import Agent, Crew, Task
    from crewai.llms.base_llm import BaseLLM

    class ScriptedLLM(BaseLLM):
        def __init__(self):
            super().__init__(model="scripted")
            self.calls = 0
            self.messages = []

        def call(self, messages, **kwargs):
            self.calls += 1
            self.messages.append([message["content"] for message in messages])
            return FUTURE_RETURN if self.calls == 1 else SAFE_MOMENTUM

    llm = ScriptedLLM()
    agent = Agent(
        role="Signal writer",
        goal="Write a point-in-time-safe signal",
        backstory="Writes deterministic test signals.",
        llm=llm,
        verbose=False,
    )
    task = Task(
        description="Return only a sigc signal.",
        expected_output="A valid sigc signal.",
        agent=agent,
        guardrail=sigc_guardrail(),
        guardrail_max_retries=2,
    )

    with pytest.raises(RuntimeError, match="look-ahead bias") as error:
        pysigc.compile(FUTURE_RETURN)

    result = Crew(agents=[agent], tasks=[task], verbose=False).kickoff()

    assert llm.calls == 2
    assert any(str(error.value) in content for content in llm.messages[1])
    assert result.raw.strip() == SAFE_MOMENTUM.strip()
