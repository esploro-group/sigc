// Render real sigc-lsp responses (lsp.json from lsp_capture.py) as an editor view.
const fs = require('fs');
const { chromium } = require(process.env.PLAYWRIGHT || 'playwright');
const d = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const out = process.argv[3];
const esc = s => s.replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;');
const KW = /\b(data|params|signal|portfolio|emit|load|from|backtest|to|csv|parquet)\b/g;
const FN = /\b(ret|zscore|rank|winsor|long_short)\b(?=\()/g;
function hl(line) {
  // tokenise strings first so keywords inside them are left alone
  return line.split(/("[^"]*")/).map((part, i) => {
    if (i % 2) return `<span class="str">${esc(part)}</span>`;
    return esc(part).replace(/(-?\b\d+(\.\d+)?\b)/g, '<span class="num">$1</span>')
      .replace(KW, '<span class="kw">$1</span>').replace(FN, '<span class="fn">$1</span>');
  }).join('');
}
const lines = d.source.replace(/\n$/, '').split('\n');
const diag = d.diagnostics[0];
const rows = lines.map((l, i) => {
  let body = hl(l) || '&nbsp;';
  if (diag && i === diag.range.start.line) {
    const a = diag.range.start.character, b = Math.min(diag.range.end.character, l.length);
    body = hl(l.slice(0, a)) + `<span class="squig">${hl(l.slice(a, b))}</span>` + hl(l.slice(b));
  }
  return `<div class="row"><span class="ln">${i + 1}</span><span class="code">${body}</span></div>`;
}).join('');
// Hover markdown: code fence + paragraphs (the only constructs sigc-lsp emits here)
const md = d.hover.contents.value;
const m = md.match(/```\w*\n([\s\S]*?)```\s*([\s\S]*)/);
const hoverHtml = `<div class="sig">${esc(m[1].trim())}</div>` + m[2].trim().split(/\n\n+/).map(p => `<p>${esc(p)}</p>`).join('');
const [hl_line, hl_col] = d.hover_pos;
const html = `<!doctype html><html><head><meta charset="utf-8"><style>
body{margin:0;background:#fbfaf7;padding:24px;font-family:-apple-system,'Segoe UI',Helvetica,Arial,sans-serif}
.win{width:980px;background:#1b2433;border-radius:10px;overflow:hidden;box-shadow:0 10px 30px rgba(20,50,79,.25);position:relative}
.tabs{background:#14324f;color:#e8e2d0;font-size:13px;padding:0 12px;display:flex}
.tab{padding:9px 14px;background:#1b2433;border-top:2px solid #b79b52}
.ed{padding:12px 0;font:14px/22px 'JetBrains Mono','DejaVu Sans Mono',Menlo,monospace;color:#d6deeb;position:relative}
.row{display:flex}.ln{width:44px;text-align:right;padding-right:16px;color:#5f7084}
.code{white-space:pre}
.kw{color:#c792ea}.fn{color:#82aaff}.str{color:#c3e88d}.num{color:#f78c6c}
.squig{text-decoration:underline wavy #ff5370;text-underline-offset:4px}
.hover{position:absolute;left:${60 + (hl_col - 2) * 8.4}px;top:${12 + (hl_line + 1) * 22 + 4}px;width:430px;background:#22304a;border:1px solid #3b4b66;border-radius:6px;padding:10px 12px;font-size:13px;color:#d6deeb;box-shadow:0 6px 18px rgba(0,0,0,.35)}
.hover .sig{font-family:'JetBrains Mono','DejaVu Sans Mono',monospace;color:#82aaff;border-bottom:1px solid #3b4b66;padding-bottom:6px;margin-bottom:6px}
.hover p{margin:4px 0;font-family:-apple-system,'Segoe UI',Helvetica,Arial,sans-serif;font-size:14px}
.panel{border-top:1px solid #2c3a52;background:#162030;color:#c9d1d9;font-size:13px}
.ph{padding:7px 14px;color:#e8e2d0;letter-spacing:.04em;font-size:12px;text-transform:uppercase;border-bottom:1px solid #2c3a52}
.prob{padding:8px 14px;display:flex;gap:10px;line-height:1.45}
.x{color:#ff5370;font-weight:700}.src{color:#8b98a9;white-space:nowrap}
.cap{font-size:12px;color:#14324f;opacity:.75;margin-top:10px}
</style></head><body><div id="wrap" style="display:inline-block"><div class="win">
<div class="tabs"><div class="tab">leaky_demo.sig</div></div>
<div class="ed">${rows}<div class="hover">${hoverHtml}</div></div>
<div class="panel"><div class="ph">Problems (1)</div>
<div class="prob"><span class="x">&#x2715;</span><span>${esc(diag.message)}</span><span class="src">${esc(diag.source)} [Ln ${diag.range.start.line + 1}, Col ${diag.range.start.character + 1}]</span></div></div>
</div><div class="cap">Diagnostics and hover text are verbatim responses from <code>sigc-lsp</code> (textDocument/publishDiagnostics, textDocument/hover), rendered as an editor view.</div></div></body></html>`;
(async () => {
  const b = await chromium.launch();
  const p = await b.newPage({ deviceScaleFactor: 2, viewport: { width: 1040, height: 600 } });
  await p.setContent(html);
  const box = await (await p.$('#wrap')).boundingBox();
  await p.screenshot({ path: out, clip: { x: box.x - 16, y: box.y - 16, width: box.width + 32, height: box.height + 24 } });
  await b.close();
  fs.writeFileSync(out.replace(/\.png$/, '.html'), html);
})();
