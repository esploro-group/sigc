#!/usr/bin/env node
// Regression check for #8: the packaged .vsix must activate on its own.
//
// Unpacks the .vsix into a temporary directory (so the repo's node_modules is
// not on the resolution path), loads the extension's entry point with a stub
// `vscode` module, calls activate() and checks that the commands register.
// Fails if a runtime dependency such as vscode-languageclient was left out.
//
// Usage: node scripts/check-vsix.js [path/to/extension.vsix]
'use strict';

const { execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');
const Module = require('module');

function fail(msg) {
    console.error(`check-vsix: FAIL: ${msg}`);
    process.exit(1);
}

const root = path.resolve(__dirname, '..');
let vsix = process.argv[2];
if (!vsix) {
    const found = fs.readdirSync(root).filter((f) => f.endsWith('.vsix'));
    if (found.length !== 1) {
        fail(`expected exactly one .vsix in ${root}, found ${found.length}; pass a path`);
    }
    vsix = path.join(root, found[0]);
}

const listing = execFileSync('unzip', ['-Z1', vsix], { encoding: 'utf8' })
    .split('\n')
    .filter(Boolean);
console.log(`check-vsix: ${path.basename(vsix)} has ${listing.length} files`);

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'sigc-vsix-'));
try {
    execFileSync('unzip', ['-q', vsix, '-d', tmp]);
    const extDir = path.join(tmp, 'extension');
    const manifest = JSON.parse(fs.readFileSync(path.join(extDir, 'package.json'), 'utf8'));
    const main = path.join(extDir, manifest.main);
    const mainFile = fs.existsSync(main) ? main : `${main}.js`;
    if (!fs.existsSync(mainFile)) {
        fail(`entry point ${manifest.main} is not in the package`);
    }

    // Stub `vscode` module: any property is callable, constructible and
    // extendable, so module-level code in bundled dependencies can load.
    const registered = [];
    const stub = () => new Proxy(function () {}, {
        get: (t, prop) => {
            if (prop === 'prototype') return t.prototype;
            if (prop === Symbol.toPrimitive) return () => '';
            if (prop === 'then') return undefined;
            return stub();
        },
        apply: () => stub(),
        construct: () => stub(),
    });
    // `commands` and `workspace` are own properties so that esbuild's ESM
    // interop helper copies them; everything else falls through to the stub.
    const vscode = Object.create(new Proxy({}, { get: () => stub() }));
    vscode.commands = {
        registerCommand: (id) => {
            registered.push(id);
            return { dispose() {} };
        },
    };
    vscode.workspace = { getConfiguration: () => ({ get: () => '' }) };

    const origResolve = Module._resolveFilename;
    Module._resolveFilename = function (request, ...rest) {
        if (request === 'vscode') return 'vscode';
        return origResolve.call(this, request, ...rest);
    };
    require.cache.vscode = { id: 'vscode', filename: 'vscode', loaded: true, exports: vscode };

    let ext;
    try {
        ext = require(mainFile);
    } catch (e) {
        fail(`loading ${manifest.main} from the packaged extension threw: ${e.message}`);
    }
    if (typeof ext.activate !== 'function') {
        fail('the entry point does not export activate()');
    }
    try {
        ext.activate({ subscriptions: [] });
    } catch (e) {
        fail(`activate() threw: ${e.message}`);
    }

    const expected = (manifest.contributes.commands || []).map((c) => c.command);
    const missing = expected.filter((c) => !registered.includes(c));
    if (missing.length) {
        fail(`commands not registered by activate(): ${missing.join(', ')}`);
    }
    console.log(`check-vsix: OK, activate() registered ${registered.join(', ')}`);
} finally {
    fs.rmSync(tmp, { recursive: true, force: true });
}
