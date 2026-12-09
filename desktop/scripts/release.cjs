const fs = require('node:fs');
const { decodePublicKey, verifyUpdaterAsset } = require('./verify-update-signature.cjs');
const path = require('node:path');

const desktop = path.join(__dirname, '..');
const source = path.join(desktop, 'src-tauri');
const configPath = path.join(source, 'tauri.release.generated.json');
const { version } = require('../src-tauri/tauri.conf.json');
const { GITHUB_REF_NAME: tag, OPENSPEEK_RELEASE_REPO: repository } = process.env;
const publicKey = process.env.OPENSPEEK_UPDATE_KEY?.trim();

const platforms = {
    'darwin-aarch64': { installer: '.dmg', update: '.app.tar.gz' },
    'darwin-x86_64': { installer: '.dmg', update: '.app.tar.gz' },
    'windows-x86_64': { installer: '.exe', update: '.exe' },
};

function verifyRelease() {
    if (!/^\d+\.\d+\.\d+$/.test(version) || tag !== `v${version}`) {
        throw new Error(`The release tag must match the stable app version v${version}.`);
    }
    const cargoVersion = fs.readFileSync(path.join(source, 'Cargo.toml'), 'utf8').match(/^version = "([^"]+)"/m)?.[1];
    if (cargoVersion !== version) throw new Error('Cargo.toml and tauri.conf.json versions do not match.');
    if (!/^[\w.-]+\/[\w.-]+$/.test(repository || '')) throw new Error('Expected a GitHub release repository in owner/name form.');
    if (!publicKey) throw new Error('The stable release requires OPENSPEEK_UPDATE_PUBLIC_KEY.');
    decodePublicKey(publicKey);
}

function configure() {
    const config = require('../src-tauri/tauri.bundle.conf.json');
    config.bundle.createUpdaterArtifacts = true;
    config.plugins = {
        updater: {
            pubkey: publicKey,
            endpoints: [`https://github.com/${repository}/releases/latest/download/latest.json`],
            requireSignedVersion: true,
        },
    };
    fs.writeFileSync(configPath, JSON.stringify(config, null, 2));
}

function collect(platform, output) {
    const { installer, update } = platforms[platform];
    const bundle = path.join(source, 'target', 'release', 'bundle');
    const stem = `svodka-${version}-${platform}`;
    function copyOne(directory, suffix) {
        const location = path.join(bundle, directory);
        const files = fs.readdirSync(location).filter(name => name.endsWith(suffix));
        if (files.length !== 1) throw new Error(`Expected one ${suffix} in ${location}, found ${files.length}.`);
        fs.copyFileSync(path.join(location, files[0]), path.join(output, stem + suffix));
    }
    fs.mkdirSync(output, { recursive: true });
    const windows = platform.startsWith('windows');
    copyOne(windows ? 'nsis' : 'dmg', installer);
    if (!windows) copyOne('macos', update);
    copyOne(windows ? 'nsis' : 'macos', update + '.sig');
}

async function finalize(output) {
    const updates = {};
    for (const [platform, { installer, update }] of Object.entries(platforms)) {
        const stem = `svodka-${version}-${platform}`;
        if (!fs.statSync(path.join(output, stem + installer)).size) throw new Error(`Empty installer for ${platform}.`);

        const asset = stem + update;
        if (!fs.statSync(path.join(output, asset)).size) throw new Error(`Empty update for ${platform}.`);
        const signature = fs.readFileSync(path.join(output, asset + '.sig'), 'utf8').trim();
        try {
            await verifyUpdaterAsset(path.join(output, asset), signature, publicKey, version);
        } catch (error) {
            throw new Error(`Invalid updater signature for ${platform}: ${error.message}`);
        }
        updates[platform] = {
            url: `https://github.com/${repository}/releases/download/${tag}/${asset}`,
            signature,
        };
    }
    fs.writeFileSync(path.join(output, 'latest.json'), JSON.stringify({ version, platforms: updates }, null, 2));
}

const [command, ...args] = process.argv.slice(2);
verifyRelease();
switch (command) {
    case 'configure': configure(); break;
    case 'collect': collect(...args); break;
    case 'finalize':
        finalize(...args).catch(error => {
            console.error(error.message);
            process.exitCode = 1;
        });
        break;
    default: throw new Error(`Unknown release command: ${command}`);
}
