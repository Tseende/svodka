const assert = require('node:assert/strict');
const { createHash, generateKeyPairSync, randomBytes, sign } = require('node:crypto');
const { mkdtemp, rm, writeFile } = require('node:fs/promises');
const { tmpdir } = require('node:os');
const { join } = require('node:path');
const { test } = require('node:test');
const { decodePublicKey, verifyUpdaterAsset } = require('./verify-update-signature.cjs');

const encode = value => Buffer.from(value).toString('base64');
const makeKey = () => {
    const id = randomBytes(8);
    const { publicKey, privateKey } = generateKeyPairSync('ed25519');
    const key = publicKey.export({ type: 'spki', format: 'der' }).subarray(-32);
    const encoded = encode(`untrusted comment: test\n${encode(Buffer.concat([Buffer.from('Ed'), id, key]))}\n`);
    return { id, privateKey, encoded };
};

function makeSignature(payload, signer, version) {
    const digest = createHash('blake2b512').update(payload).digest();
    const detached = sign(null, digest, signer.privateKey);
    const record = Buffer.concat([Buffer.from('ED'), signer.id, detached]);
    const comment = `timestamp:123\tfile:test.bin\tversion:${version}`;
    const global = sign(null, Buffer.concat([detached, Buffer.from(comment)]), signer.privateKey);
    return encode(`untrusted comment: test\n${encode(record)}\ntrusted comment: ${comment}\n${encode(global)}\n`);
}

test('fails closed on absent or malformed public key', () => {
    assert.throws(() => decodePublicKey(''), /Invalid Minisign/);
    assert.throws(() => decodePublicKey(encode('not a Minisign key')), /Invalid Minisign/);
});

test('accepts a signed asset; rejects mismatched key, bytes, version, or modified metadata', async t => {
    const cwd = await mkdtemp(join(tmpdir(), 'svodka-sign-test-'));
    t.after(() => rm(cwd, { force: true, recursive: true }));
    const file = join(cwd, 'update.bin');
    const bytes = Buffer.from('example updater payload');
    const signer = makeKey();
    const signature = makeSignature(bytes, signer, '1.0.0');
    await writeFile(file, bytes);
    await verifyUpdaterAsset(file, signature, signer.encoded, '1.0.0');
    await assert.rejects(verifyUpdaterAsset(file, signature, makeKey().encoded, '1.0.0'), /wrong signing key/);
    await assert.rejects(verifyUpdaterAsset(file, signature, signer.encoded, '1.0.1'), /signed version/);
    const altered = encode(Buffer.from(signature, 'base64').toString('utf8').replace('version:1.0.0', 'version:1.0.1'));
    await assert.rejects(verifyUpdaterAsset(file, altered, signer.encoded, '1.0.1'), /verification failed/);
    await writeFile(file, 'changed updater payload');
    await assert.rejects(verifyUpdaterAsset(file, signature, signer.encoded, '1.0.0'), /verification failed/);
});
