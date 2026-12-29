// SPDX-License-Identifier: GPL-3.0-or-later
const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const assert = require('node:assert/strict');
const dir = process.argv[2];
const tag = process.env.GITHUB_REF_NAME;
for (const platform of ['darwin-aarch64','darwin-x86_64','windows-x86_64']) {
    const meta = JSON.parse(fs.readFileSync(path.join(dir,`svodka-tinyasr-${platform}.json`),'utf8'));
    assert.equal(meta.platform,platform); assert.equal(meta.tag,tag);
    assert.equal(meta.native_smoke_test,true);
    assert.equal(meta.name,`svodka-tinyasr-cli-${platform}${platform.startsWith('windows')?'.exe':''}`);
    assert.equal(meta.source,`svodka-tinyasr-source-${platform}.tar.gz`);
    const runtime = fs.readFileSync(path.join(dir,meta.name));
    const source = fs.readFileSync(path.join(dir,meta.source));
    assert.equal(runtime.length,meta.size); assert(source.length>0);
    assert.equal(crypto.createHash('sha256').update(runtime).digest('hex'),meta.sha256);
    assert.equal(crypto.createHash('sha256').update(source).digest('hex'),meta.source_sha256);
}
console.log('Verified all three optional TinyASR binaries and corresponding source archives.');
