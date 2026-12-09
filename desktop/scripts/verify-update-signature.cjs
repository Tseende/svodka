const { createHash, createPublicKey, verify } = require('node:crypto');
const { createReadStream } = require('node:fs');

const ED25519_SPKI_PREFIX = Buffer.from('302a300506032b6570032100', 'hex');

function base64(input, length) {
    const bytes = Buffer.from(input ?? '', 'base64');
    if (!bytes.length || bytes.toString('base64') !== input || (length !== undefined && bytes.length !== length)) {
        throw new Error('Invalid Minisign encoding.');
    }
    return bytes;
}

function lines(encoded, count) {
    const entries = base64(encoded).toString('utf8').trimEnd().split(/\r?\n/);
    if (entries.length !== count || !entries[0].startsWith('untrusted comment: ')) {
        throw new Error('Invalid Minisign record.');
    }
    return entries;
}

function decodePublicKey(publicKey) {
    const [, encodedKey] = lines(publicKey, 2);
    const bytes = base64(encodedKey, 42);
    if (!['Ed', 'ED'].includes(bytes.subarray(0, 2).toString('ascii'))) {
        throw new Error('Unsupported Minisign public key.');
    }
    return {
        id: bytes.subarray(2, 10),
        key: createPublicKey({
            type: 'spki',
            format: 'der',
            key: Buffer.concat([ED25519_SPKI_PREFIX, bytes.subarray(10)]),
        }),
    };
}

async function verifyUpdaterAsset(file, signature, publicKey, version) {
    const { id, key } = decodePublicKey(publicKey);
    const [, encoded, comment, global] = lines(signature, 4);
    const bytes = base64(encoded, 74);
    const marker = 'trusted comment: ';
    if (bytes.subarray(0, 2).toString('ascii') !== 'ED' || !bytes.subarray(2, 10).equals(id) ||
        !comment.startsWith(marker)) {
        throw new Error('Unsupported Minisign signature or wrong signing key.');
    }
    const detached = bytes.subarray(10);
    const trusted = comment.slice(marker.length);
    // Current Tauri signs both the BLAKE2b-512 payload digest and the detached signature
    // followed by the version-bearing trusted comment. Verify both before trusting metadata.
    const hash = createHash('blake2b512');
    for await (const chunk of createReadStream(file)) hash.update(chunk);
    if (!verify(null, hash.digest(), key, detached) ||
        !verify(null, Buffer.concat([detached, Buffer.from(trusted)]), key, base64(global, 64))) {
        throw new Error('Cryptographic verification failed.');
    }
    const versions = trusted.split('\t').filter(field => field.startsWith('version:'));
    if (versions.length !== 1 || versions[0] !== `version:${version}`) {
        throw new Error('The signed version does not match the manifest.');
    }
}

module.exports = { decodePublicKey, verifyUpdaterAsset };
