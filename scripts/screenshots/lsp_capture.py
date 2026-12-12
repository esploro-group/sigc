"""Drive the real sigc-lsp over stdio and record its responses."""
import json, subprocess, sys, pathlib
lsp, sig_path, out = sys.argv[1], sys.argv[2], sys.argv[3]
text = pathlib.Path(sig_path).read_text()
uri = "file://" + str(pathlib.Path(sig_path).resolve())
p = subprocess.Popen([lsp], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
def send(m):
    b = json.dumps(m).encode(); p.stdin.write(b"Content-Length: %d\r\n\r\n" % len(b) + b); p.stdin.flush()
def recv():
    hdr = b""
    while not hdr.endswith(b"\r\n\r\n"): hdr += p.stdout.read(1)
    n = int([l for l in hdr.decode().split("\r\n") if l.lower().startswith("content-length")][0].split(":")[1])
    return json.loads(p.stdout.read(n))
def wait(pred):
    while True:
        m = recv()
        if pred(m): return m
send({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"processId":None,"rootUri":None,"capabilities":{}}})
init = wait(lambda m: m.get("id")==1)
send({"jsonrpc":"2.0","method":"initialized","params":{}})
send({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"sigc","version":1,"text":text}}})
diags = wait(lambda m: m.get("method")=="textDocument/publishDiagnostics")
# hover over the first occurrence of `zscore`
line = next(i for i,l in enumerate(text.splitlines()) if "zscore" in l)
col = text.splitlines()[line].index("zscore") + 2
send({"jsonrpc":"2.0","id":2,"method":"textDocument/hover","params":{"textDocument":{"uri":uri},"position":{"line":line,"character":col}}})
hover = wait(lambda m: m.get("id")==2)
send({"jsonrpc":"2.0","id":3,"method":"shutdown"}); wait(lambda m: m.get("id")==3)
send({"jsonrpc":"2.0","method":"exit"})
json.dump({"server":init["result"].get("serverInfo"),"source":text,"diagnostics":diags["params"]["diagnostics"],"hover":hover["result"],"hover_pos":[line,col]}, open(out,"w"), indent=1)
print(json.dumps({"diagnostics":diags["params"]["diagnostics"],"hover":hover["result"]}, indent=1)[:1500])
