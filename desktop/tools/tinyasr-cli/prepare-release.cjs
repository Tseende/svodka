// SPDX-License-Identifier: GPL-3.0-or-later
// Build optional standalone release assets, never included in the MIT installer.
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { execFileSync } = require('node:child_process');
const [platform, output] = process.argv.slice(2);
const targets = { 'darwin-x86_64': 'x86_64-apple-darwin', 'darwin-aarch64': 'aarch64-apple-darwin', 'windows-x86_64': 'x86_64-pc-windows-msvc' };
const target = targets[platform];
const tag = process.env.GITHUB_REF_NAME;
const repo = process.env.OPENSPEEK_RELEASE_REPO;
if (!target || !output || !/^v\d+\.\d+\.\d+$/.test(tag || '') || !/^[\w.-]+\/[\w.-]+$/.test(repo || '')) throw new Error('Expected platform, output, stable tag and owner/repo');
const out = path.resolve(output);
fs.mkdirSync(out, { recursive: true });
const root = fs.mkdtempSync(path.join(os.tmpdir(), 'tinyasr-release-'));
const cli = path.join(root, 'tinyasr-cli');
const targetDir = path.join(root, 'target');
const revision = '39021c5372df3d311c9968583c60331e03ab097b';
const name = `svodka-tinyasr-cli-${platform}${platform.startsWith('windows') ? '.exe' : ''}`;
const source = `svodka-tinyasr-source-${platform}.tar.gz`;
const manifest = `svodka-tinyasr-${platform}.json`;
const run = (cmd, args, opts={}) => execFileSync(cmd, args, {cwd: cli, stdio: 'inherit', ...opts});
try {
    fs.mkdirSync(cli);
    for (const file of ['Cargo.toml', 'Cargo.lock', 'LICENSE', 'README.md', 'fetch-upstream.sh', 'prepare-release.cjs', 'verify-release.cjs', 'src']) fs.cpSync(path.join(__dirname, file), path.join(cli,file), {recursive:true});
    // CI and local releases start from the exact published upstream revision, not ignored local files.
    run('bash', ['fetch-upstream.sh']);
    const commit = run('git', ['-C','upstream','rev-parse','HEAD'], {stdio:'pipe', encoding:'utf8'}).trim();
    if (commit !== revision) throw new Error('Unexpected upstream revision');
    fs.rmSync(path.join(cli,'upstream','.git'), {recursive:true,force:true});
    fs.mkdirSync(path.join(cli,'.cargo'));
    const cargoConfig = run('cargo', ['vendor','--locked','--versioned-dirs','vendor'], {stdio:['ignore','pipe','inherit'], encoding:'utf8'});
    fs.writeFileSync(path.join(cli,'.cargo','config.toml'), cargoConfig);
    const rustVersion = run('rustc',['--version','--verbose'], {stdio:'pipe',encoding:'utf8'});
    fs.writeFileSync(path.join(cli,'BUILD.txt'), `TinyASR upstream ${revision}\nTarget ${target}\n${rustVersion}\nRebuild: cargo build --release --locked --offline --target ${target}\nSource includes the adapter, upstream, lockfile, vendored dependency source and licenses.\nModel weights are separately obtained from https://huggingface.co/TelegramMessenger/TinyASR (see license there).\n`);
    run('cargo',['build','--release','--locked','--offline','--target',target,'--target-dir',targetDir]);
    const binary = path.join(targetDir,target,'release',platform.startsWith('windows')?'svodka-tinyasr-cli.exe':'svodka-tinyasr-cli');
    // Native CI executes every platform binary before collecting. Cross-built local artifacts still need native QA.
    const native = (process.platform === 'win32' && process.arch === 'x64' && platform === 'windows-x86_64') ||
      (process.platform === 'darwin' && platform === (process.arch === 'arm64' ? 'darwin-aarch64' : 'darwin-x86_64'));
    if (native) {
        const version = run(binary,['--version'],{stdio:'pipe',encoding:'utf8'}).trim();
        if (version !== 'svodka-tinyasr-cli 0.1.0') throw new Error('Unexpected TinyASR executable version');
    } else if (process.env.GITHUB_ACTIONS === 'true') throw new Error('Run helper smoke test on its native platform');
    fs.copyFileSync(binary, path.join(out,name));
    const archiveFd=fs.openSync(path.join(out,source),'w');
    try { run('tar',['-czf','-','tinyasr-cli'],{cwd:root,stdio:['ignore',archiveFd,'inherit']}); }
    finally { fs.closeSync(archiveFd); }
    const bytes=fs.readFileSync(path.join(out,name));
    if (!bytes.length || bytes.length > 64*1024*1024) throw new Error('Unexpected helper size');
    const sha256=crypto.createHash('sha256').update(bytes).digest('hex');
    const base=`https://github.com/${repo}/releases/download/${tag}/`;
    const metadata={platform,tag,name,source,size:bytes.length,sha256,source_sha256:crypto.createHash('sha256').update(fs.readFileSync(path.join(out,source))).digest('hex'),native_smoke_test:native,upstream:revision};
    fs.writeFileSync(path.join(out,manifest),JSON.stringify(metadata,null,2)+'\n');
    if (process.env.GITHUB_ENV) fs.appendFileSync(process.env.GITHUB_ENV, `SVODKA_TINYASR_RUNTIME_URL=${base}${name}\nSVODKA_TINYASR_SOURCE_URL=${base}${source}\nSVODKA_TINYASR_RUNTIME_SIZE=${bytes.length}\nSVODKA_TINYASR_RUNTIME_SHA256=${sha256}\n`);
    console.log(JSON.stringify(metadata,null,2));
} finally { fs.rmSync(root,{recursive:true,force:true}); }
