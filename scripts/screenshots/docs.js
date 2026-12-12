const { chromium } = require(process.env.PLAYWRIGHT || 'playwright');
(async () => {
  const b = await chromium.launch();
  const p = await b.newPage({ deviceScaleFactor: 1.5, viewport: { width: 1280, height: 860 } });
  await p.goto('file://' + process.argv[2]);
  await p.waitForTimeout(800);
  await p.screenshot({ path: process.argv[3] });
  await b.close();
})();
