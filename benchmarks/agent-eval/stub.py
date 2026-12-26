"""Offline adapter used only by the command smoke tests."""

import json
import sys
import time

case = sys.argv[1]
request = json.loads(input())
if case == "helper":
    import subprocess

    subprocess.Popen([sys.executable, "-c", "import time; time.sleep(12)"])
    time.sleep(12)
if case == "oversize":
    print("x" * 300000, flush=True)
    sys.exit()
if case == "stop":
    sys.exit()
if case == "wait":
    time.sleep(6)
if case == "bad":
    print("invalid", flush=True)
    sys.exit()
if case == "double":
    for n in (1, 5):
        print(json.dumps(dict(turn=request["turn"], op="trial", n=n)), flush=True)
    input()
    input()
if case == "retry":
    print(json.dumps(dict(turn=request["turn"], op="select", n=9)), flush=True)
    request = json.loads(input())
    assert request["result"] is None
if case == "report":
    print(json.dumps(dict(turn=request["turn"], op="report")), flush=True)
    request = json.loads(input())
for n in [1, 5]:
    print(json.dumps(dict(turn=request["turn"], op="trial", n=n)), flush=True)
    request = json.loads(input())
    assert request["result"] is not None
if case == "abstain":
    action = dict(op="abstain")
else:
    action = dict(op="select", n=5 if case == "five" else 1)
print(json.dumps(dict(turn=request["turn"], **action)), flush=True)
input()
