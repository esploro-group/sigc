// Render captured terminal output (with ANSI colours) into a terminal-styled
// page and screenshot it. Usage: node term.js <in.txt> <out.png> "<title>" "<command>"
const fs = require('fs');
const { chromium } = require(process.env.PLAYWRIGHT || 'playwright');
const [inFile, outFile, title, command] = process.argv.slice(2);
const raw = fs.readFileSync(inFile, 'utf8');
const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const COLORS = { 31: '#ff7b72', 32: '#7ee787', 33: '#e3b341', 34: '#79c0ff', 35: '#d2a8ff', 36: '#a5d6ff', 90: '#8b949e' };
function ansiToHtml(text) {
  let out = '', st = {};
  const parts = text.split(/\x1b\[([0-9;]*)m/);
  for (let i = 0; i < parts.length; i++) {
    if (i % 2 === 0) {
      if (!parts[i]) continue;
      const css = [];
      if (st.fg) css.push(`color:${st.fg}`);
      if (st.bold) css.push('font-weight:700');
      if (st.dim) css.push('opacity:.6');
      out += css.length ? `<span style="${css.join(';')}">${esc(parts[i])}</span>` : esc(parts[i]);
    } else {
      for (const c of (parts[i] || '0').split(';').map(Number)) {
        if (c === 0) st = {};
        else if (c === 1) st.bold = true;
        else if (c === 2) st.dim = true;
        else if (c === 22) { st.bold = false; st.dim = false; }
        else if (c === 39) st.fg = null;
        else if (COLORS[c]) st.fg = COLORS[c];
      }
    }
  }
  return out;
}
const html = `<!doctype html><html><head><meta charset="utf-8"><style>
body{margin:0;background:#fbfaf7;padding:28px;font-family:-apple-system,'Segoe UI',Helvetica,Arial,sans-serif}
.win{background:#0d1b2a;border-radius:10px;box-shadow:0 10px 30px rgba(20,50,79,.25);overflow:hidden;display:inline-block;min-width:860px;max-width:1100px}
.bar{background:#14324f;color:#e8e2d0;font-size:13px;padding:9px 14px;display:flex;align-items:center;gap:8px}
.dot{width:11px;height:11px;border-radius:50%;display:inline-block}
.t{margin-left:10px;opacity:.85}
pre{margin:0;padding:16px 20px 20px;color:#e6edf3;font:14px/1.5 'JetBrains Mono','DejaVu Sans Mono',Menlo,Consolas,monospace;white-space:pre-wrap}
.prompt{color:#b79b52}
</style></head><body><div class="win"><div class="bar"><span class="dot" style="background:#ff5f56"></span><span class="dot" style="background:#ffbd2e"></span><span class="dot" style="background:#27c93f"></span><span class="t">${esc(title)}</span></div><pre><span class="prompt">$</span> ${esc(command)}\n${ansiToHtml(raw.replace(/\s+$/, ''))}</pre></div></body></html>`;
(async () => {
  const b = await chromium.launch();
  const p = await b.newPage({ deviceScaleFactor: 2, viewport: { width: 1200, height: 1600 } });
  await p.setContent(html);
  const el = await p.$('.win');
  const box = await el.boundingBox();
  await p.screenshot({ path: outFile, clip: { x: box.x - 20, y: box.y - 20, width: box.width + 40, height: box.height + 40 } });
  await b.close();
  fs.writeFileSync(outFile.replace(/\.png$/, '.html'), html);
})();
